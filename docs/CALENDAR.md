# Calendar in the launcher

Brayan asked: calendar gets its own page in the launcher, and can it
sign in to Google? Short answer: page is built, local ICS works now,
Google sign-in is designed but not wired yet. Nothing fakes a
connected state.

## What works now

- Launcher page `Calendar` (alias `cal`, Mod+K from root): month grid
  left, agenda right, filters Agenda / Today / Week / Sources.
- Local ICS import: drop `.ics` files in `~/.config/matcha/calendar/`
  (override `MATCHA_CALENDAR_DIR`, or single file `MATCHA_ICS_PATH`).
  Parsed locally, capped at 5 MB per file, simple RRULE expansion
  (DAILY/WEEKLY/MONTHLY/YEARLY + INTERVAL/COUNT/UNTIL, max 366
  occurrences). Floating/TZID times read as local wall time; UTC (`Z`)
  converts with the local offset. Monthly/yearly steps are approximate
  (30/365 days), a documented limit.
- Root search surfaces upcoming events; the root calendar widget shows
  the next events or an honest empty label ("No calendar source" vs
  "No events coming up").
- Sources tab always shows both sources with honest status. Enter on
  Local ICS opens the folder; Enter on Google shows the sign-in status.

## Google Calendar: options

1. **ICS export (works today, zero OAuth).** Google Calendar settings
   can export a calendar as `.ics`; drop it in the folder above.
   Downside: manual re-export, goes stale.
2. **Private ICS URL (next easiest).** Google gives a secret iCal URL
   per calendar. Matcha could fetch it on a timer and cache locally.
   The URL is a bearer secret: store it in the keyring or a 0600 file,
   never log it, cap size/timeout/redirects. No OAuth app needed.
3. **Full OAuth (the real sign-in).** Authorization code + PKCE,
   system browser, loopback redirect `127.0.0.1:<ephemeral>`, strict
   `state` check, read-only scope only:
   `https://www.googleapis.com/auth/calendar.readonly`.
   Tokens in the OS keyring (`org.freedesktop.secrets`) or a 0600 file
   at `~/.config/matcha/google-calendar-token.json`. Disconnect revokes
   and deletes. Costs: needs a Google Cloud project + client ID, and
   an unverified app in testing mode gets 7-day refresh-token expiry;
   public distribution needs Google verification. The launcher stays
   read-only either way: no event editing, no embedded webview.

Current code has the stub interface (`GoogleState` in
`shell-ui/src/live_data.rs`): it reports Not connected, or Token
present if a token file exists, and never claims sync works. Wiring
option 2 or 3 is a follow-up decision for Brayan.

## Privacy

Calendar data stays on the machine. ICS files are read locally.
Weather is the only network call in the launcher widgets (Open-Meteo,
coordinates only, `MATCHA_WEATHER=off` disables). Usage frecency is
ids + counts in `$XDG_STATE_HOME/matcha/usage.txt` at 0600, never
query text, clearable from root Mod+K ("Clear Usage History").
