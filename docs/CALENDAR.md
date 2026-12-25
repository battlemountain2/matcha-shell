# Calendar in the launcher

Brayan asked: calendar gets its own page in the launcher, and can it
sign in to Google? Short answer: page is built, local ICS and Private
ICS URL sync both work now, and full Google OAuth sign-in is designed
as a follow-up (not wired yet). Nothing fakes a connected state.

## What works now

- Launcher page `Calendar` (alias `cal`, Mod+K from root): month grid
  left, agenda right, filters Agenda / Today / Week / Sources.
- Local ICS import: drop `.ics` files in `~/.config/matcha/calendar/`
  (override `MATCHA_CALENDAR_DIR`, or single file `MATCHA_ICS_PATH`).
  Parsed locally on a worker thread (launcher never blocks on it),
  capped at 32 files / 5 MB per file / 10 MB total / 4000 events.
  A file without a `VCALENDAR` wrapper is a failed import, reported
  as invalid, never counted as an empty source. RRULE expansion uses
  real calendar arithmetic (DAILY/WEEKLY/MONTHLY/YEARLY + INTERVAL/
  COUNT/UNTIL, weekly BYDAY, monthly BYDAY ordinals and BYMONTHDAY,
  EXDATE; invalid dates like Jan 31 in February are skipped, not
  drifted). Unsupported RRULE parts fall back to the DTSTART
  occurrence only. Floating/TZID times read as local wall time;
  UTC (`Z`) converts with the local offset. Elapsed timed events
  today are filtered out of the agenda and root widget.
- Private ICS URL sync (opt-in, read-only): paste a secret `https://`,
  `webcal://`, or `webcals://` calendar feed URL (upgraded to `https://`).
  - **Configure:** Open Settings → Launcher → **Private ICS URL** (or
    Calendar page → Sources → Enter on **Private ICS URL**, or Mod+K →
    **Set Private ICS URL**). Press Ctrl+V to paste (reads via `wl-paste`
    with a bounded deadline) or type directly, then press Enter to save
    and trigger a refresh. Input is masked on screen.
  - **Remove:** Select **Remove Private ICS URL** in Settings or
    **Clear Private ICS URL** in the Calendar Mod+K menu and confirm
    the prompt (Enter to confirm, Esc to cancel). Removal deletes the
    stored URL file and local cache, cancels any in-flight refresh, and
    immediately purges private events from the UI.
- Root search surfaces upcoming events; the root calendar widget shows
  the next events (with a `· stale` indicator when displaying stale
  cached data) or an honest empty label ("No calendar source",
  "No events coming up", "Private ICS · awaiting refresh", or a
  redacted error label).
- Sources tab always shows both sources with honest, redacted status.
  Enter on Local ICS opens the folder; Enter on Private ICS URL opens
  the masked entry prompt.

## Google Calendar: options

1. **ICS export (works today, zero OAuth).** Google Calendar settings
   can export a calendar as `.ics`; drop it in the folder above.
   Downside: manual re-export, goes stale.
2. **Private ICS URL (works today, zero OAuth).** In your calendar
   provider's settings, copy the secret iCal/ICS feed address and paste
   it into Matcha using the instructions above. Treat that address as a
   bearer secret: do not commit it, paste it into logs, or share it.
   No OAuth app is needed.
3. **Full OAuth (not wired yet).** Authorization code + PKCE, system
   browser, loopback redirect `127.0.0.1:<ephemeral>`, strict `state`
   check, read-only calendar scope only. Tokens would live in the OS
   keyring (`org.freedesktop.secrets`) or a `0600` file, and disconnect
   would revoke and delete. Costs: needs a Google Cloud project + client
   ID, and unverified apps in testing mode have 7-day refresh-token
   expiry. The launcher stays read-only either way: no event editing,
   no embedded webview.

## Privacy & security

- **Storage:** The private URL is stored atomically at
  `$XDG_CONFIG_HOME/matcha/private-calendar-url.txt` (override
  `MATCHA_PRIVATE_ICS_URL_PATH`) with `0600` permissions from creation.
  The cached calendar is stored atomically at
  `$XDG_CACHE_HOME/matcha/private-calendar.ics` (override
  `MATCHA_PRIVATE_ICS_CACHE_PATH`) with `0600` permissions and **never**
  contains the source URL. Instead, the cache header binds it to a
  domain-separated SHA-256 hash of the source URL; replacing or
  clearing the URL invalidates the cache immediately. Both reads use
  `O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK` and verify ownership and `0600`
  mode via `fstat`.
- **Network & SSRF protection:** Only `https://` is fetched (`webcal://`
  and `webcals://` are upgraded to `https://`), with no userinfo/creds
  allowed. On every hop (initial fetch and redirects), DNS is resolved
  with a bounded deadline, **all** resolved addresses are validated
  against loopback, private, link-local, CGNAT, multicast, reserved,
  and metadata ranges, and `curl` is pinned to the approved IP via
  stdin config (`resolve = ...`, `noproxy = "*"`). The URL, host,
  token, and resolved IP are never placed in argv; `-q` disables
  `.curlrc`, and stderr is discarded.
- **Bounds & recovery:** Fetches enforce timeout, size (5 MB), and
  redirect (3 hops) limits. ICS parsing enforces line (50,000), byte
  per line (8 KB), VEVENT (10,000), field (128), and aggregate event
  (4,000) limits, uses panic-safe UTF-8 parsing, and validates/parses
  before updating the cache. Worker refreshes carry a generation
  counter so stale, cleared, or panicked workers cannot repopulate
  private events or resurrect deleted caches.
- **Redaction:** Status labels, error messages, Settings subtitles,
  masked input, and `Capture` debug formatting never emit the URL,
  host, path, query token, HTTP status line, or response body.
- **Clipboard history:** If you use a clipboard manager such as
  `cliphist`, clear the copied secret URL from clipboard history after
  pasting it into Matcha.
- **Other launcher data:** Weather (Open-Meteo, coordinates only) can
  be disabled with `MATCHA_WEATHER=off`. Usage frecency stores ids,
  launch counts, and last-used Unix timestamps in
  `$XDG_STATE_HOME/matcha/usage.txt`, created `0600`, never query text,
  and can be paused or cleared from the root Mod+K menu.
