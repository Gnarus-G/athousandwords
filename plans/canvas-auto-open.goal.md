# Canvas automatic opening

Goal: Publishing a visual automatically opens the dedicated canvas on this desktop.
Done when: With no app running, publishing opens the app and the exact revision reports rendered with a connected viewer.

## Facts
- The user expects automatic opening; an accepted publication alone is insufficient.
- The service started before the graphical session and lacked DISPLAY and WAYLAND_DISPLAY.
- The managed service source is in the dotfiles home profile.

## Corrections log
- 2026-11-29: User reported no canvas appeared and reiterated that it should have opened automatically.

## Verification
- Changed the service from default.target to graphical-session.target, ordered after graphical-session-pre.target, with PartOf=graphical-session.target.
- Restarted the service, stopped the diagnostic app, and published the existing image as revision 3.
- Exact revision status: rendered, viewer_connected=true.
- systemd unit verification passed; dotfiles machine-plan tests: 52 passed.
