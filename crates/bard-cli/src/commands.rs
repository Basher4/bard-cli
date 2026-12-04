use crate::{AuthCommand, Cli, Command, ConfigCommand, MemoriesCommand};
use anyhow::{bail, Context, Result};
use bard_core::auth::browser::import_browser_candidates;
use bard_core::config::{config_path, AppConfig, LocalState};
use bard_core::{
    BrowserChoice, ConversationContext, Credentials, GeminiClient, SendRequest, StreamEvent,
    ThinkingLevel, TurnResult,
};
use bard_ui::{
    build_presenter, copy_to_clipboard, OutputMode, Presenter, ReplFrontend, ReplOptions,
    TurnHeader,
};
use futures_util::StreamExt;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;

pub async fn dispatch(
    mut cli: Cli,
    mut cfg: AppConfig,
    presenter: &mut Box<dyn Presenter>,
) -> Result<()> {
    let model_override = cli.model.clone().or_else(|| cfg.default_model.clone());
    let thinking_override = match cli.thinking.as_deref() {
        Some(raw) => Some(
            ThinkingLevel::parse(raw)
                .with_context(|| format!("invalid --thinking '{raw}' (use low|medium|high)"))?,
        ),
        None => cfg.default_thinking,
    };

    let command = cli.command.take();
    match command {
        Some(Command::Auth { action }) => handle_auth(action, &cfg, presenter).await,
        Some(Command::Config { action }) => handle_config(action, &mut cfg),
        Some(Command::Chat {
            cid,
            continue_last,
            gem,
            temp,
            save_images,
        }) => {
            start_interactive(
                &cli,
                &cfg,
                presenter.show_thoughts(),
                false,
                model_override,
                thinking_override,
                cid,
                continue_last,
                gem,
                temp,
                save_images,
            )
            .await
        }
        Some(Command::Tui {
            cid,
            continue_last,
            gem,
            temp,
            save_images,
        }) => {
            start_interactive(
                &cli,
                &cfg,
                presenter.show_thoughts(),
                true,
                model_override,
                thinking_override,
                cid,
                continue_last,
                gem,
                temp,
                save_images,
            )
            .await
        }
        Some(Command::List { limit }) => {
            let client = connect_client(&cfg).await?;
            let page = client.list_conversations(limit, None).await?;
            presenter.show_conversations(&page.items);
            Ok(())
        }
        Some(Command::Search { query, limit }) => {
            let client = connect_client(&cfg).await?;
            let hits = client.search_conversations(&query, limit).await?;
            presenter.show_search_results(&query, &hits);
            Ok(())
        }
        Some(Command::Show { cid, limit }) => {
            let client = connect_client(&cfg).await?;
            let detail = client.get_conversation(&cid, limit).await?;
            presenter.show_conversation(&detail);
            Ok(())
        }
        Some(Command::Export {
            cid,
            output,
            limit,
        }) => {
            let client = connect_client(&cfg).await?;
            let detail = client.get_conversation(&cid, limit).await?;
            let md = detail.to_markdown();
            if let Some(path) = output {
                std::fs::write(&path, &md)?;
                presenter.on_info(&format!("Exported conversation to {}", path.display()));
            } else {
                print!("{md}");
            }
            Ok(())
        }
        Some(Command::Rename { cid, title }) => {
            let client = connect_client(&cfg).await?;
            client.rename_conversation(&cid, &title).await?;
            presenter.on_info(&format!("Renamed {cid} to '{title}'."));
            Ok(())
        }
        Some(Command::Pin { cid }) => {
            let client = connect_client(&cfg).await?;
            client.pin_conversation(&cid, true).await?;
            presenter.on_info(&format!("Pinned {cid}."));
            Ok(())
        }
        Some(Command::Unpin { cid }) => {
            let client = connect_client(&cfg).await?;
            client.pin_conversation(&cid, false).await?;
            presenter.on_info(&format!("Unpinned {cid}."));
            Ok(())
        }
        Some(Command::Delete { cid, yes }) => {
            if !yes && io::stdin().is_terminal() {
                print!("Delete conversation {cid}? [y/N] ");
                io::stdout().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
                    presenter.on_info("Cancelled.");
                    return Ok(());
                }
            }
            let client = connect_client(&cfg).await?;
            client.delete_conversation(&cid).await?;
            presenter.on_info(&format!("Deleted {cid}."));
            Ok(())
        }
        Some(Command::Models) => {
            let mut client = connect_client(&cfg).await?;
            let catalog = client.list_models().await?;
            presenter.show_models(&catalog);
            Ok(())
        }
        Some(Command::Gems) => {
            let client = connect_client(&cfg).await?;
            let gems = client.list_gems().await?;
            presenter.show_gems(&gems);
            Ok(())
        }
        Some(Command::Memories { action }) => {
            let client = connect_client(&cfg).await?;
            match action {
                MemoriesCommand::List => {
                    let items = client.list_memories().await?;
                    presenter.show_memories(&items);
                }
                MemoriesCommand::Add { content } => {
                    let id = client.create_memory(&content).await?;
                    if let Some(id) = id {
                        presenter.on_info(&format!("Saved memory ({id})."));
                    } else {
                        presenter.on_info("Saved memory.");
                    }
                }
                MemoriesCommand::Delete { id } => {
                    client.delete_memory(&id).await?;
                    presenter.on_info(&format!("Deleted memory {id}."));
                }
            }
            Ok(())
        }
        None => {
            // Collect optional piped stdin
            let stdin_text = if !io::stdin().is_terminal() {
                let mut buf = String::new();
                io::stdin().read_to_string(&mut buf)?;
                let trimmed = buf.trim().to_string();
                if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed)
                }
            } else {
                None
            };

            let prompt_arg = cli.prompt.join(" ").trim().to_string();
            let combined_prompt = match (prompt_arg.is_empty(), stdin_text) {
                (false, Some(piped)) => Some(format!("{prompt_arg}\n\n{piped}")),
                (false, None) => Some(prompt_arg),
                (true, Some(piped)) => Some(piped),
                (true, None) => None,
            };

            match combined_prompt {
                Some(prompt) => {
                    run_one_shot(
                        &cfg,
                        presenter,
                        prompt,
                        model_override,
                        thinking_override,
                        cli.files,
                        cli.continue_last,
                        cli.conversation_id,
                        cli.gem,
                        cli.temp,
                        cli.copy,
                        cli.save_images,
                    )
                    .await
                }
                None => {
                    start_interactive(
                        &cli,
                        &cfg,
                        presenter.show_thoughts(),
                        false,
                        model_override,
                        thinking_override,
                        cli.conversation_id.clone(),
                        cli.continue_last,
                        cli.gem.clone(),
                        cli.temp,
                        cli.save_images.clone(),
                    )
                    .await
                }
            }
        }
    }
}

async fn connect_client(cfg: &AppConfig) -> Result<GeminiClient> {
    let creds = Credentials::load()?;
    Ok(GeminiClient::connect(creds, cfg).await?)
}

async fn handle_auth(
    action: AuthCommand,
    cfg: &AppConfig,
    presenter: &mut Box<dyn Presenter>,
) -> Result<()> {
    match action {
        AuthCommand::Login(args) => {
            let candidates = if let Some(ref header) = args.cookie {
                vec![Credentials::from_cookie_header(header, "manual:cookie")?]
            } else if let Some(psid) = args.psid {
                vec![Credentials::from_psid(psid, args.psidts, "manual:psid")]
            } else {
                let browser_str = args.browser.as_deref().unwrap_or(&cfg.browser);
                let choice = BrowserChoice::parse(browser_str)?;
                presenter.on_status(&format!("Importing cookies from browser ({browser_str})..."));
                import_browser_candidates(choice)?
            };

            let mut last_err = None;
            for creds in candidates {
                presenter.on_status(&format!(
                    "Verifying session ({}) with gemini.google.com...",
                    creds.source
                ));
                match GeminiClient::connect_exact(creds.clone(), cfg).await {
                    Ok(client) => {
                        client.credentials().save()?;
                        let info = client.account_info().await?;
                        presenter.show_account(&info);
                        return Ok(());
                    }
                    Err(e) => last_err = Some(e),
                }
            }

            Err(last_err
                .map(anyhow::Error::from)
                .unwrap_or_else(|| anyhow::anyhow!("authentication failed")))
        }
        AuthCommand::Refresh => {
            presenter.on_status("Refreshing session cookies via accounts.google.com/RotateCookies...");
            let client = connect_client(cfg).await?;
            match client.refresh_session().await {
                Ok(outcome) => {
                    if outcome.cookies_updated {
                        presenter.on_info("Rotated and saved fresh session cookies.");
                    } else if outcome.rate_limited {
                        presenter.on_info("Session cookies are already fresh (rotation cooldown active).");
                    } else {
                        presenter.on_info("Session verified and up to date.");
                    }
                    let info = client.account_info().await?;
                    presenter.show_account(&info);
                    Ok(())
                }
                Err(e) => Err(e.into()),
            }
        }
        AuthCommand::Status => {
            let client = connect_client(cfg).await?;
            let info = client.account_info().await?;
            presenter.show_account(&info);
            Ok(())
        }
        AuthCommand::Logout => {
            if Credentials::clear()? {
                presenter.on_info("Removed locally stored credentials.");
            } else {
                presenter.on_info("No stored credentials found.");
            }
            Ok(())
        }
    }
}

fn handle_config(action: ConfigCommand, cfg: &mut AppConfig) -> Result<()> {
    match action {
        ConfigCommand::Show => {
            let toml = toml::to_string_pretty(cfg)?;
            print!("{toml}");
        }
        ConfigCommand::Set { key, value } => {
            cfg.set_key(&key, &value)?;
            cfg.save()?;
            eprintln!("Updated config: {key} = {value}");
        }
        ConfigCommand::Path => {
            println!("{}", config_path()?.display());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_one_shot(
    cfg: &AppConfig,
    presenter: &mut Box<dyn Presenter>,
    prompt: String,
    model_query: Option<String>,
    thinking: Option<ThinkingLevel>,
    files: Vec<PathBuf>,
    continue_last: bool,
    conversation_id: Option<String>,
    gem: Option<String>,
    temporary: bool,
    copy: bool,
    save_images: Option<PathBuf>,
) -> Result<()> {
    let mut client = connect_client(cfg).await?;

    let (model_id, model_label) = client
        .resolve_model(model_query.as_deref(), thinking)
        .await?;

    let context = if let Some(ref cid) = conversation_id {
        let detail = client.get_conversation(cid, 50).await?;
        detail.last_context()
    } else if continue_last {
        let state = LocalState::load();
        match state.last_context {
            Some(ctx) if !ctx.is_empty() => ctx,
            _ => bail!("no previous conversation recorded; start a chat first or pass --id <CID>"),
        }
    } else {
        ConversationContext::default()
    };

    let gem_id = match gem.as_deref() {
        Some(q) => Some(client.resolve_gem(q).await?.id),
        None => None,
    };

    let attachment_names: Vec<String> = files
        .iter()
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();

    presenter.on_stream_start(&TurnHeader {
        model_label: model_label.clone(),
        temporary,
        attachment_names,
    });

    let req = SendRequest {
        prompt,
        model_id,
        context,
        files,
        gem_id,
        temporary,
    };

    let mut stream = client.send_message(req, model_label).await?;
    let mut final_result: Option<TurnResult> = None;

    while let Some(ev) = stream.next().await {
        match ev? {
            StreamEvent::Metadata { .. } => {}
            StreamEvent::ThoughtDelta { delta } => presenter.on_thought_delta(&delta),
            StreamEvent::TextDelta { delta } => presenter.on_text_delta(&delta),
            StreamEvent::Done(res) => {
                presenter.on_turn_complete(&res);
                final_result = Some(res);
            }
        }
    }

    if let Some(res) = final_result {
        if temporary {
            if !res.context.is_empty() {
                let _ = client.delete_conversation(&res.context.cid).await;
            }
        } else if !res.context.is_empty() {
            let mut state = LocalState::load();
            state.last_context = Some(res.context.clone());
            state.last_title = res.title.clone();
            let _ = state.save();
        }

        if copy {
            match copy_to_clipboard(&res.text) {
                Ok(tool) => presenter.on_info(&format!("Copied response to clipboard ({tool}).")),
                Err(e) => presenter.on_error(&format!("clipboard failed: {e}")),
            }
        }

        if let Some(dir) = save_images {
            for (idx, img) in res.images.iter().enumerate() {
                let filename = format!(
                    "gemini_{}_{}.png",
                    chrono::Utc::now().timestamp(),
                    idx + 1
                );
                let dest = dir.join(filename);
                client.download_image(&img.url, &dest).await?;
                presenter.on_info(&format!("Saved image to {}", dest.display()));
            }
        }
    }

    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn start_interactive(
    cli: &Cli,
    cfg: &AppConfig,
    show_thoughts: bool,
    force_tui: bool,
    model_query: Option<String>,
    thinking: Option<ThinkingLevel>,
    cid: Option<String>,
    continue_last: bool,
    gem: Option<String>,
    temporary: bool,
    save_images_dir: Option<PathBuf>,
) -> Result<()> {
    let use_tui = should_use_tui(cli, cfg, force_tui)?;

    if use_tui {
        return start_tui(
            cli,
            cfg,
            model_query,
            thinking,
            cid,
            continue_last,
            gem,
            temporary,
            save_images_dir,
        )
        .await;
    }

    let output_mode = if cli.json {
        OutputMode::Json
    } else if cli.raw {
        OutputMode::Plain
    } else {
        OutputMode::Auto
    };
    let repl_presenter = build_presenter(output_mode, show_thoughts);
    start_repl(
        cfg,
        repl_presenter,
        model_query,
        thinking,
        cid,
        continue_last,
        gem,
        temporary,
        save_images_dir,
    )
    .await
}

fn should_use_tui(cli: &Cli, cfg: &AppConfig, force_tui: bool) -> Result<bool> {
    if cli.repl {
        return Ok(false);
    }
    if cli.json || cli.raw {
        return Ok(false);
    }

    let env_pref = std::env::var("BARD_FRONTEND").ok();
    let mode = if force_tui || cli.tui {
        "tui"
    } else if let Some(ref e) = env_pref {
        e.as_str()
    } else {
        cfg.ui.frontend.as_str()
    };

    let wants_tui = match mode.trim().to_ascii_lowercase().as_str() {
        "tui" => true,
        "repl" => false,
        _ => is_tui_capable_terminal(),
    };

    if wants_tui && !cfg!(feature = "tui") {
        if force_tui || cli.tui {
            bail!("this build of bard-cli was compiled without the `tui` feature");
        }
        return Ok(false);
    }

    if (force_tui || cli.tui) && (!io::stdin().is_terminal() || !io::stdout().is_terminal()) {
        bail!("TUI requires an interactive TTY (use `--repl` or pass a prompt for non-TTY use)");
    }

    Ok(wants_tui)
}

fn is_tui_capable_terminal() -> bool {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return false;
    }
    if std::env::var("TERM")
        .map(|t| t.eq_ignore_ascii_case("dumb"))
        .unwrap_or(false)
    {
        return false;
    }
    match crossterm::terminal::size() {
        Ok((cols, rows)) => cols >= 50 && rows >= 12,
        Err(_) => false,
    }
}

#[cfg(feature = "tui")]
#[allow(clippy::too_many_arguments)]
async fn start_tui(
    cli: &Cli,
    cfg: &AppConfig,
    model_query: Option<String>,
    thinking: Option<ThinkingLevel>,
    cid: Option<String>,
    continue_last: bool,
    gem: Option<String>,
    temporary: bool,
    save_images_dir: Option<PathBuf>,
) -> Result<()> {
    // Do NOT block on network calls before entering the TUI — load only tiny
    // local state (< 1ms) and let the TUI connect & fetch asynchronously with
    // clear live status indicators.
    let (initial_context, initial_title) = if let Some(ref cid) = cid {
        (
            ConversationContext {
                cid: cid.clone(),
                ..Default::default()
            },
            None,
        )
    } else if continue_last {
        let state = LocalState::load();
        (state.last_context.unwrap_or_default(), state.last_title)
    } else {
        (ConversationContext::default(), None)
    };

    let show_thoughts_override = if cli.show_thoughts {
        Some(true)
    } else if cli.no_thoughts {
        Some(false)
    } else {
        None
    };

    let summary = bard_tui::run_tui(
        cfg.clone(),
        bard_tui::TuiOptions {
            initial_model: model_query,
            initial_thinking: thinking,
            initial_context,
            initial_title,
            initial_gem_query: gem,
            temporary,
            save_images_dir,
            show_thoughts_override,
        },
    )
    .await?;

    if summary.temporary_deleted {
        println!("Temporary chat deleted.");
    } else if let Some(cid) = summary.conversation_id {
        let label = summary.title.as_deref().unwrap_or(&cid);
        println!("✦ Saved \"{label}\" · resume: bard-cli chat {cid}");
    }

    Ok(())
}

#[cfg(not(feature = "tui"))]
#[allow(clippy::too_many_arguments)]
async fn start_tui(
    _cli: &Cli,
    _cfg: &AppConfig,
    _model_query: Option<String>,
    _thinking: Option<ThinkingLevel>,
    _cid: Option<String>,
    _continue_last: bool,
    _gem: Option<String>,
    _temporary: bool,
    _save_images_dir: Option<PathBuf>,
) -> Result<()> {
    bail!("this build of bard-cli was compiled without the `tui` feature")
}

#[allow(clippy::too_many_arguments)]
async fn start_repl(
    cfg: &AppConfig,
    presenter: Box<dyn Presenter>,
    model_query: Option<String>,
    thinking: Option<ThinkingLevel>,
    cid: Option<String>,
    continue_last: bool,
    gem: Option<String>,
    temporary: bool,
    save_images_dir: Option<PathBuf>,
) -> Result<()> {
    let client = connect_client(cfg).await?;

    let (initial_context, initial_title) = if let Some(ref cid) = cid {
        let detail = client.get_conversation(cid, 50).await?;
        (detail.last_context(), detail.title)
    } else if continue_last {
        let state = LocalState::load();
        (
            state.last_context.unwrap_or_default(),
            state.last_title,
        )
    } else {
        (ConversationContext::default(), None)
    };

    let initial_gem = match gem.as_deref() {
        Some(q) => {
            let g = client.resolve_gem(q).await?;
            Some((g.id, g.name))
        }
        None => None,
    };

    let mut repl = ReplFrontend::new(
        client,
        presenter,
        ReplOptions {
            initial_model: model_query,
            initial_thinking: thinking,
            initial_context,
            initial_title,
            initial_gem,
            temporary,
            save_images_dir,
        },
    )
    .await?;

    repl.run().await
}
