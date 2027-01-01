# Support and contributors

Party Player is free software and local-first. The Master app includes **Support** and
**Contributors & Sponsors** pages so you can find official ways to help the project and
see who contributes to it. These pages exist only in the Master; the guest web app and
the party/TV screen never show funding links, reminder prompts or supporter data.

## Where to find Support

- Open **Support** in the Master workspace navigation.
- Or open **Settings → Support & reminders** and choose **Open Support**.
- The **Contributors & Sponsors** page is available from **Support**, from
  **Settings → Support & reminders**, and from the Master navigation.

The Support page lists only funding channels that maintainers have actually configured
and verified. GitHub Sponsors is configured at
[github.com/sponsors/oopen](https://github.com/sponsors/oopen). Other channels appear
only when they are enabled; otherwise the page shows a clear pending-accounts notice
instead of placeholder or dead links. Enabled channels appear with their provider name
and open in your browser; Party Player never embeds a payment page or loads a funding
platform inside the app.

## Non-financial ways to help

Even without a funding channel, the Support page always offers ways to contribute:

- **Share Party Player** with friends, hosts or venues (using your system share sheet or
  copying the project link).
- **Star the repository** on GitHub to help others discover the project.
- **Report bugs or request features** through the issue tracker.
- **Join discussions** to ask questions and share ideas.
- **Improve code, documentation or translations** by reading the contributor guide.
- **Send feedback** about how you use Party Player.

## Contributors & Sponsors

The **Contributors & Sponsors** page renders two public groups from data embedded in
the app:

- curated **contributors** with an optional public role and profile link;
- public, opt-in **sponsors** from supported funding platforms, with an optional public
  profile link.

Only public display names and public profile links are stored and shown. Amounts,
emails, payment identifiers, private sponsorships and other private fields are never
collected or displayed. The page works offline and is part of the installed app; it
does not make network requests to funding platforms. If a public snapshot is missing or
cannot be read, the page shows the built-in fallback or a clean empty state.

### Removal and opt-out

Sponsor recognition is opt-in and contributors are curated by maintainers. To remove a
name or correct a link, contact the maintainers through the project's public issue
tracker or other project channels. Maintainers remove the entry from the curated list
or source data, refresh the public snapshot, and ship the updated embedded data. See
[the maintainer funding guide](../developer/funding.md) for the repository procedure.

## Support reminders

The Master may occasionally show a small, non-modal support reminder that links to the
Support page. Reminders are optional and designed to stay out of the way:

- At least **7 days** must pass after first use before a reminder can appear.
- After an impression, the next reminder window is randomized between **72 and 168
  hours** later, with a minimum gap of **72 hours** between impressions.
- At most **3 reminders** are shown in any rolling **30-day** period.
- Reminders are **never shown while a track is loaded, playing or paused**, and never
  while a party or guest server is active.
- Reminders are **never shown when no funding channel is configured**.
- The reminder does not take focus, does not open a modal, and does not interrupt
  playback or a party.

Choose **Not now** to snooze reminders for **14 days**, or **Don't remind me again** to
turn them off permanently on this device. You can also change the **Don't remind me
again** switch at any time in **Settings → Support & reminders**, including turning
reminders back on.

Reminder state is stored only in the local `settings.json` file on the Master device.
There is no account, server state or network tracking involved.

## Privacy

The funding and contributor pages are local-only:

- no analytics, telemetry, tracking pixels or click tracking;
- no referral parameters added to links;
- no runtime requests to funding platforms from the app;
- external links open only when you choose them, through your browser;
- reminder preferences never leave your device.

Public funding data is updated by repository automation in CI, not by the running app.
See [the maintainer funding guide](../developer/funding.md) for how accounts, public
snapshots and privacy checks are maintained.
