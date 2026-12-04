# Gemini Web Backend Architecture & Reverse-Engineering Notes

> Captured against live `https://gemini.google.com` (`boq_gemini-web-uiserver_20261203.15_p0`, December 2026).
> Use this document as a reference when debugging regressions, adding new features, or adapting `bard-cli` to future Google backend changes.

---

## 1. High-Level Overview

Gemini Web is a Google Wiz/Boq Angular application served from `https://gemini.google.com/app`. It talks to Google backends over four distinct mechanisms:

| Mechanism | Base URL | Auth | Used For |
| --- | --- | --- | --- |
| **HTML Bootstrap** | `https://gemini.google.com/app` | Session cookies | Extracts XSRF (`SNlM0e`), build label (`cfb2h`), session ID (`FdrFJe`), user info, and feature flags (`TSDtV`). |
| **Boq `batchexecute`** | `https://gemini.google.com/_/BardChatUi/data/batchexecute` | Session cookies + `at` (`SNlM0e`) | All unary CRUD RPCs (models, conversations, search, history, rename, pin, delete, Gems, memories, storage quota). |
| **Streaming Generation (`StreamGenerate`)** | `https://gemini.google.com/_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate` | Session cookies + `at` (`SNlM0e`) | Chunked JSON streaming for chat generation, multi-turn context, file attachments, thoughts, and citations. **Currently used by `bard-cli`.** |
| **WebChannel Protobuf (`processSession`)** | `https://geminiweb-pa.clients6.google.com/v1/processSession` | Cookies + `SAPISIDHASH` + `X-Goog-Api-Key` + `X-Server-Token` | Newer bidirectional WebChannel/protobuf streaming transport observed in the browser UI. Documented below as a migration path if `StreamGenerate` is ever retired. |
| **File Upload** | `https://content-push.googleapis.com/upload` | `Push-ID` header | Multipart upload for local files/images; returns a TTL-scoped `/contrib_service/ttl_1d/...` reference passed into generation requests. |

---

## 2. Authentication & Session Cookies

### Required Cookies
Requests to `gemini.google.com` authenticate via standard Google first-party cookies:
- **`__Secure-1PSID`** *(required)* — primary session identifier.
- **`__Secure-1PSIDTS`** — short-lived rotating timestamp token (rotated periodically by Google).
- **`__Secure-1PSIDCC`** / **`__Secure-3PSID`** / **`__Secure-3PSIDTS`** / **`SID`** / **`SAPISID`** / **`HSID`** / **`SSID`** / **`APISID`** — accompanying session & origin-bound cookies.

> **Failure mode to recognize:** When `__Secure-1PSIDTS` becomes stale, `GET /app` and `batchexecute` RPCs often continue returning HTTP 200, while `StreamGenerate` responds with a generic error string (`"Sorry, something went wrong. Please try your request again."` or `"I encountered an error doing what you asked."`). Refreshing cookies (`bard-cli auth login`) or persisting rotated `Set-Cookie` headers resolves it.

### Cookie Persistence & Automatic Rotation (`RotateCookies`)
Google's Gemini Web frontend runs a hidden `RotateCookiesPage` heartbeat that periodically refreshes `__Secure-1PSIDTS`, `__Secure-3PSIDTS`, `SIDCC`, `__Secure-1PSIDCC`, and `__Secure-3PSIDCC` via:

```text
POST https://accounts.google.com/RotateCookies
Content-Type: application/json
Cookie: <current cookies>

[000,"-0000000000000000000"]
```

- **HTTP 200**: Returns fresh `Set-Cookie` headers for `__Secure-1PSIDTS`, `__Secure-3PSIDTS`, `SIDCC`, `__Secure-1PSIDCC`, and `__Secure-3PSIDCC`, along with a body like `)]}'\n\n[["identity.hfcr",600],["di",37]]` where `identity.hfcr` (`600` seconds = 10 min) is Google's recommended high-frequency rotation interval.
- **HTTP 429**: Cooldown still active (rotated recently); still returns `SIDCC`/`__Secure-*PSIDCC` and the `identity.hfcr` cadence.

How `bard-cli` keeps sessions alive automatically ([protocol/mod.rs](crates/bard-core/src/protocol/mod.rs), [client.rs](crates/bard-core/src/client.rs)):
1. `bard-cli` stores cookies, `last_rotated_at`, and `rotate_interval_secs` in `~/.config/bard-cli/credentials.json` (`0600` permissions) — see [auth/mod.rs](crates/bard-core/src/auth/mod.rs).
2. On connect (`GeminiClient::connect`), before streaming, and on a background timer inside the TUI (every `identity.hfcr - 60s`, ~9 minutes), `bard-cli` proactively calls `POST https://accounts.google.com/RotateCookies` and persists rotated cookies atomically across all cloned clients (`Arc<RwLock<Credentials>>`).
3. During session bootstrap (`GET /app`), any `Set-Cookie` headers returned by Google are merged into `credentials.json`.
4. If `GET /app` still reports `SessionExpired` (for instance, if the user's open browser rotated the session jar while `bard-cli` was closed), `bard-cli` automatically tries `RotateCookies` first and then silently re-imports fresh cookies from the stored browser source (`firefox`, `chrome`, `brave`, `chromium`, or `orca`) before failing.
5. `bard-cli auth refresh` (or `/refresh` in the TUI) triggers a manual rotation on demand. Environment overrides (`BARD_COOKIE`, or `BARD_1PSID` + `BARD_1PSIDTS`) bypass local file persistence.

### Browser Cookie Storage Details
Implemented in [auth/browser.rs](crates/bard-core/src/auth/browser.rs). All SQLite databases (plus `-wal`, `-shm`, `-journal` sidecars) are copied into a temporary directory before opening read-only so running browsers are never locked:
- **Firefox**: `~/.config/mozilla/firefox/*/cookies.sqlite` (newer XDG layout on Linux/Fedora), `~/.mozilla/firefox/*/cookies.sqlite`, Flatpak/Snap, and macOS profile roots. Table `moz_cookies`, stored in plaintext. All profiles are scanned newest-first.
- **Chrome / Brave / Chromium**: Native, Flatpak, Snap, and macOS profile roots across all profile subdirectories (`Default`, `Profile 1`, ..., checking both `Cookies` and `Network/Cookies`). Supports:
  - `v10` (Linux `"peanuts"`, 1 PBKDF2-HMAC-SHA1 iteration; macOS Keychain, 1003 iterations)
  - `v11` (Linux GNOME Keyring / Secret Service via `secret-tool` and KDE Wallet via `kwallet-query`, 1 PBKDF2-HMAC-SHA1 iteration, AES-128-CBC with IV = 16 spaces)
  - Chromium >= 130 32-byte `SHA256(host_key)` plaintext prefix stripping.
- **Orca embedded browser**: `~/.config/orca/Partitions/orca-browser/Cookies`. Chromium SQLite schema (`cookies` table), stored in plaintext `value` column.

---

## 3. Session Bootstrap (`WIZ_global_data`)

`GET https://gemini.google.com/app` returns HTML embedding `window.WIZ_global_data` as JSON. Key fields:

| Key | Purpose | Example |
| --- | --- | --- |
| `SNlM0e` | Anti-XSRF token sent as form parameter `at` on every POST | `<xsrf_token>` |
| `cfb2h` | Frontend build label sent as query parameter `bl` | `boq_gemini-web-uiserver_20261203.15_p0` |
| `FdrFJe` | Numeric session ID sent as query parameter `f.sid` | `1234567890123456789` |
| `oPEP7c` | Signed-in account email | `user@gmail.com` |
| `S06Grb` | Numeric Google user ID | `100000000000000000000` |
| `TSDtV` | JSON string of `{ token, flags }` containing feature flags & model hex-ID groups (e.g., flag `45732476` lists thinking-level variant IDs) | — |

If `SNlM0e` is absent from the HTML response, the cookies are logged out or expired.

---

## 4. `batchexecute` Wire Protocol

### Request Format
```text
POST https://gemini.google.com/_/BardChatUi/data/batchexecute
  ?rpcids=<RPC_ID>
  &source-path=%2Fapp
  &bl=<cfb2h>
  &f.sid=<FdrFJe>
  &hl=en
  &_reqid=<incrementing_int>
  &rt=c
```

Headers:
- `Cookie: <cookie_header>`
- `Content-Type: application/x-www-form-urlencoded;charset=utf-8`
- `X-Same-Domain: 1`
- `Origin: https://gemini.google.com`
- `Referer: https://gemini.google.com/`

Form body:
```text
f.req=[[["<RPC_ID>","<JSON_ENCODED_PAYLOAD>",null,"generic"]]]&at=<SNlM0e>
```

### Response Framing (`rt=c`)
All `batchexecute` and `StreamGenerate` responses begin with Google's anti-XSSI prefix followed by length-prefixed JSON lines:

```text
)]}'

<length>
[["wrb.fr","<RPC_ID>","<ESCAPED_INNER_JSON>",null,null,null,"generic"],["di",101],["af.httprm",...]]
25
[["e",4,null,null,169]]
```

Parsing rules ([protocol/mod.rs](crates/bard-core/src/protocol/mod.rs)):
1. Process line-by-line; ignore `)]}'`, blank lines, and numeric length lines.
2. Parse any line starting with `[[` as a JSON array.
3. For each inner array `item` where `item[0] == "wrb.fr"` and `item[2]` is a string, JSON-decode `item[2]` to obtain the RPC payload.
4. Error envelopes appear either as `["er", null, null, null, null, <http_code>, ...]` or `["wrb.fr", null, null, null, null, [<error_code>]]` (e.g., `[13]` = malformed header/request).

---

## 5. `BardFrontendService` RPC Reference

### Implemented in `bard-cli` ([client.rs](crates/bard-core/src/client.rs))

| RPC ID | Service Method | Request Payload | Response Notes |
| --- | --- | --- | --- |
| `otAQ7b` | `GetUserStatus` | `[]` | `data[15]` = array of available models: `[hex_id, name, label, capabilities, ..., related_ids(6), is_default(7), code(8), ..., title(10), desc(11), badge(12)]`. `data[24][1]` = policy entries with thinking levels (`1=Low`, `4=Medium`, `2=High`). `data[19]` = tools & sources metadata. |
| `MaZiqc` | `ListConversations` | `[limit, page_token_or_null, [0, null, 1]]` | `data[1]` = next page token; `data[2]` = rows `[cid(0), title(1), pinned(2), ..., [ts_sec, ts_nsec](5), ..., last_rcid(21)]`. |
| `qNCTkf` | `SearchConversations` | `[query, limit]` | `data[0]` = hits `[[cid, title, ..., [ts_sec, ts_nsec]], title_match_spans, [[1, snippet, ts, spans, rid]], scores]`. |
| `hNvQHb` | `ListConversationTurns` | `[cid, limit, null, 1, [0], [4], null, 1]` | `data[0]` = turns (newest-first!). Each turn: `t[0]=[cid, rid]`, `t[2][0][0]=user_prompt`, `t[2][4]=model_hex_id`, `t[3][0][0]=candidate` (`cand[0]=rcid`, `cand[1][0]=text`, `cand[37][0][0]=thoughts`). |
| `MUAZcd` | `UpdateConversation` | `[null, [["title"]], [cid, new_title]]` | FieldMask update (`field 2 = FieldMask`, `field 3 = Conversation`). |
| `YRqng` | `BatchPinConversations` | `[[cid, ...], pinned_bool]` | Pins (`true`) or unpins (`false`) one or more conversations. |
| `GzXR5e` | `DeleteConversation` | `[cid]` | Permanently deletes a conversation. |
| `CNgdBe` | `ListBots` | `[kind, [locale], 0]` | `kind`: `2` = custom Gems, `3` = predefined/system Gems, `4` = all. `data[2]` = `[[gem_id, [name, description, ...]], ...]`. |
| `ZKcapf` | `ListMemories` | `[]` | `data[0]` = `[[memory_id, content], ...]`. |
| `xVRQX` | `CreateMemory` | `[[null, content]]` | Creates a Saved Info / Memory item; returns created ID in `data[0][0]`. |
| `Ok9j9b` | `DeleteMemory` | `[memory_id]` | Deletes a Saved Info / Memory item. |
| `yrsZZd` | `GetStorageQuota` | `[]` | `data[0]` = `[status, used_bytes, total_bytes, ...]`. |

### Additional RPCs Discovered (Available for Future Iterations)

Extracted directly from the `boq-gemini-web-uiserver` JS bundle:

- **Conversations**: `KDNZr` (`BranchConversation`), `BU8M4c` (`BatchDeleteConversations`), `EqPOKe` (`GetConversationTurn`), `mL845e` (`ListPinnedItems`), `NkpXw` (`AbortGeneration`)
- **Sharing**: `fuVx7` (`CreateSharedConversation`), `OXxBcc` (`ListSharedConversations`), `SgORbf` (`DeleteSharedConversation`), `ujx1Bf` (`GetSharedConversation`)
- **Gems (Bots)**: `HcT8bb` (`GetBot`), `oMH3Zd` (`CreateBot`), `kHv0Vd` (`UpdateBotMetadata`), `UXcSJb` (`DeleteBot`), `Nwkn9` (`DeleteBotAndConversations`)
- **Memories**: `gSnMcd` (`UpdateMemory`), `YgU2Cc` (`DeleteAllMemories`), `iWb15` (`RetrieveMemories`)
- **Scheduled Tasks**: `XPSWpd` (`GetAllTasks`), `Jba3ib` (`CreateTask`), `HRoTod` (`UpdateTask`), `DH63Df` (`PauseTask`), `uFEB7` (`ResumeTask`), `Q4Gw3c` (`DeleteTask`)
- **Quota & Status**: `aPya6c` (`CheckQuota`), `qpEbW` (`CheckGeminiQuota`), `VxUbXb` (`CheckModeFeatureQuota`)
- **Audio / TTS**: `ehqUIc` (`GetAvailableVoices`), `JLpPJe` (`GetTtsStream`), `XqA3Ic` (`GetTts`)
- **Canvas / Artifacts**: `VNbbrc` (`ListArtifactVersions`), `vCj0tc` (`GetArtifactVersion`), `V59Ybc` (`CreateArtifactVersion`), `ZiDWTc` (`StreamGenerateArtifact`)
- **User Preferences**: `ESY5D` (`ReadUserPreferences`), `L5adhe` (`UpdateUserPreferences`)
- **MCP Servers**: `SFvMZb` (`ListCustomMcpServers`), `MgfGLc` (`ListMcpTools`), `xNfTUc` (`CallMcpTool`)

---

## 6. Streaming Chat Generation

### Protocol A: `StreamGenerate` (Current Implementation in [stream.rs](crates/bard-core/src/protocol/stream.rs))

```text
POST https://gemini.google.com/_/BardChatUi/data/assistant.lamda.BardFrontendService/StreamGenerate
  ?bl=<cfb2h>&f.sid=<FdrFJe>&hl=en&_reqid=<reqid>&rt=c
```

#### Model Selection Header
Models are selected via a JSPB header whose field 5 (0-based index 4) is the 16-character hex model ID discovered from `otAQ7b`:

```text
x-goog-ext-525001261-jspb: [1,null,null,null,"<model_hex_id>"]
```

- **Important:** Index 4 MUST be a bare JSON string, **not** an array (wrapping it as `["<id>"]` returns error `[13]`).
- Observed model hex IDs (dynamically fetched via `otAQ7b` so `bard-cli` does not depend on hardcoded values):
  - `8c46e95b1a07cecc` — **Auto**
  - `56fdd199312815e2` — **4 Hydrogen**
  - `e6fa609c3fa255c0` — **4 Neon** (Low thinking; Medium = `9d8ca3786ebdfbea`, High = `797f3d0293f288ad`)
  - `95a4c0abcba24364` — **4 Carbon**

#### Request Body (`f.req`)
```json
[null, "<inner_json>"]
```
Where `<inner_json>` is a JSON-stringified array:
```json
[
  ["<prompt_text>"],
  ["en"],
  ["<cid>", "<rid>", "<rcid>"]
]
```
- **First turn**: `["", "", ""]`.
- **Follow-up turns**: Pass `cid`, `rid`, and `rcid` from the previous turn's response (or from `hNvQHb` when resuming an existing conversation).
- **File attachments**: Replace index 0 with:
  ```json
  ["<prompt_text>", 0, null, [[["<remote_path>", 1, null, "<mime_type>"], "<file_name>"]]]
  ```
- **Gems**: Pad `inner_json` with `null` up to index 19 and set `inner_json[19] = "<gem_id>"`.

#### Streaming Response Schema
Each `wrb.fr` frame contains a **cumulative** snapshot (not deltas). Key JSON paths inside the parsed inner array `payload`:
- `payload[1]` → `[cid, rid, ...]`
- `payload[2][0][0]` → auto-generated conversation title (appears on final chunk of new conversations)
- `payload[4][0]` → primary candidate `cand`:
  - `cand[0]` → `rcid` (response choice ID)
  - `cand[1][0]` → cumulative Markdown response text (ignore transient placeholder strings starting with `http://googleusercontent.com/card_content/`)
  - `cand[37][0][0]` → cumulative model reasoning / thoughts text (when present)
  - `cand[12][7][0]` → generated images array (`img[0][3][3]` or `img[0][0]` = URL; append `=s0` for full resolution when downloading with session cookies)
  - `cand[12][1]` → web images array (`img[0][0][0]` = URL)
  - `cand[4]`, `cand[12][0]`, `cand[31]` → grounded web search citation URLs & titles
- **Code execution blocks**: Gemini emits fenced blocks tagged with query strings such as ```` ```python?code_reference&code_event_index=1 ```` and ```` ```text?code_stdout&code_event_index=1 ````; `bard-ui` normalizes these to `python` and `output`.

To produce incremental streaming events (`StreamEvent::ThoughtDelta` and `StreamEvent::TextDelta`), `stream.rs` tracks `prev_thoughts` and `prev_text` and emits the newly appended suffix on each frame.

---

### Protocol B: WebChannel `v1/processSession` (Future Migration Reference)

During browser inspection, the web UI initiated chat turns using Google WebChannel over:
```text
https://geminiweb-pa.clients6.google.com/v1/processSession
```

Observed 3-step handshake:
1. **Session open (`POST`)**:
   - Query params: `VER=8&RID=<rid>&CVER=22&X-HTTP-Session-Id=gsessionid&$httpHeaders=<encoded_headers>`
   - Body: `count=0`
   - Embedded `$httpHeaders`:
     - `Authorization: SAPISIDHASH <ts>_<sha1> SAPISID1PHASH ... SAPISID3PHASH ...` (standard Google `SHA1("<ts> <SAPISID> https://gemini.google.com")`)
     - `X-Goog-AuthUser: 0`
     - `X-Goog-Api-Key: <api_key>`
     - `X-Server-Token: <token from WIZ_global_data>`
     - `x-goog-ext-525001261-bin: <base64 protobuf>` (decoded fields: `f1=1`, `f5=<16-char hex model ID>`, `f7=<locale>`, `f8=1`, `f9=<capability bytes>`, `f12=2`, `f15=3`, `f16=1`, `f17=<uuid>`, `f18=<build label>`, `f28=<timezone>`)
     - `X-WebChannel-Content-Type: application/x-protobuf`
   - Returns `SID` and `gsessionid`.
2. **Backchannel stream (`GET`)**:
   - Query params: `gsessionid=<id>&VER=8&RID=rpc&SID=<sid>&AID=0&CI=0&TYPE=xmlhttp`
   - Streams server-pushed base64 protobuf frames.
3. **Send turn (`POST`)**:
   - Query params: `VER=8&gsessionid=<id>&SID=<sid>&RID=<rid+1>&AID=0`
   - Body: `count=2&ofs=0&req0___data__=<base64_session_config_pb>&req1___data__=<base64_prompt_pb>`
   - `req0___data__` contains `{ f1: { f1: { f1: 1, f2: "<model_hex_id>", f3: "<locale>", f4: "<uuid>" }, f2: 0, f8: ... } }`
   - `req1___data__` contains `{ f2: { f1: 1, f9: { f1: "<prompt_text>" } } }`

If Google eventually deprecates `StreamGenerate`, implementing this WebChannel client behind `bard-core`'s existing `EventStream` interface requires zero changes to `bard-ui` or `bard-cli`.

---

## 7. File Upload Protocol ([upload.rs](crates/bard-core/src/protocol/upload.rs))

```text
POST https://content-push.googleapis.com/upload
Push-ID: feeds/mcudyrk2a4khkz
Content-Type: multipart/form-data
```

- Single form part named `file` with filename and MIME type (e.g., `text/plain`, `image/png`, `application/pdf`).
- Returns plain text path: `/contrib_service/ttl_1d/<opaque_token>`.
- Pass `[[[remote_path, 1, null, mime_type], file_name]]` in slot 3 of the `StreamGenerate` prompt array.

---

## 8. Transport & Network Reliability Notes

Several subtle HTTP/network behaviors were observed during live testing and are handled in [protocol/mod.rs](crates/bard-core/src/protocol/mod.rs) and [stream.rs](crates/bard-core/src/protocol/stream.rs):

1. **HTTP/1.1 (`http1_only`)**: Avoids HTTP/2 stream-level protocol resets from Google edge servers when sending large Cookie headers from non-browser TLS fingerprints.
2. **`Accept-Encoding: identity` on `StreamGenerate`**: Prevents intermediate gzip/brotli block buffering so chunks flush immediately as Gemini generates tokens.
3. **IPv4 + Fast-Fail Connect Retry**: `gemini.google.com` resolves to multiple IPv4/IPv6 edge addresses; binding IPv4 with a short `connect_timeout` (3s), `read_timeout` (configurable, default 120s), keep-alive pooling, and up to 4 pre-response retries avoids stalling on any single unreachable edge IP.

---

## 9. Playbook for Future Maintenance

If an endpoint, model ID, or RPC schema changes in the future:

1. **Check bootstrap tokens**: Inspect `window.WIZ_global_data` on `https://gemini.google.com/app` in DevTools (verify `SNlM0e`, `cfb2h`, `FdrFJe`, `oPEP7c`, `S06Grb`).
2. **Refresh the RPC ID table**: In the browser console on `gemini.google.com/app`, extract all current `BardFrontendService` RPC IDs from loaded bundles:
   ```js
   (async () => {
     const urls = performance.getEntriesByType("resource")
       .map(r => r.name)
       .filter(u => u.includes("boq-gemini-web-uiserver") && u.includes("/_/js/"));
     const rpcs = {};
     for (const u of urls) {
       const t = await (await fetch(u)).text();
       for (const m of t.matchAll(/jc:"([A-Za-z0-9_-]{5,10})",wc:[^"]*"\/BardFrontendService\.([A-Za-z0-9_]+)"/g)) {
         rpcs[m[2]] = m[1];
       }
     }
     console.log(rpcs);
   })();
   ```
3. **Inspect live model & thinking IDs**: Call `otAQ7b` (`[]`) and inspect `data[15]` (models), `data[24]` (thinking policies), and `JSON.parse(WIZ_global_data.TSDtV).flags`.
4. **Update only `bard-core`**:
   - Auth & browser DBs → [crates/bard-core/src/auth/](crates/bard-core/src/auth/mod.rs)
   - Session bootstrap & `batchexecute` → [crates/bard-core/src/protocol/mod.rs](crates/bard-core/src/protocol/mod.rs)
   - Streaming generation & candidate field indices → [crates/bard-core/src/protocol/stream.rs](crates/bard-core/src/protocol/stream.rs)
   - File uploads → [crates/bard-core/src/protocol/upload.rs](crates/bard-core/src/protocol/upload.rs)
   - RPC payloads & response parsers → [crates/bard-core/src/client.rs](crates/bard-core/src/client.rs)
