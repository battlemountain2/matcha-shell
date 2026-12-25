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
`shell-ui/src/live_data.rs`): it reports Not connected, or "Token
file present · sign-in unavailable" if a token file exists. Token
contents are never read, an empty/malformed file changes nothing,
and the stub never counts as a calendar source or claims Connected.
Wiring option 2 or 3 is a follow-up decision for Brayan.

## Privacy

Calendar data stays on the machine. ICS files are read locally.
Weather is the only network call in the launcher widgets (Open-Meteo,
coordinates only, `MATCHA_WEATHER=off` disables and hides the cached
card). Usage frecency stores ids, launch counts, and last-used Unix
timestamps in `$XDG_STATE_HOME/matcha/usage.txt`, created 0600, never
query text. It is counted only after a successful launch, and can be
paused/resumed or cleared from every root Mod+K menu ("Pause Usage
History" / "Clear Usage History"); the pause state persists.
