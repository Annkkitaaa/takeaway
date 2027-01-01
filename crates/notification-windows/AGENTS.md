# notification-windows

Custom always-on-top overlay notifications for Windows, matching the macOS collapsed/expanded notification surface.

The overlay is a layered Win32 popup window (not a system toast) so click, dismiss, timeout, options, footer, and expand behavior can map to the shared notification callbacks.

## What a pop-up can show

- A title, one line of text (or the time left), an icon, and a bar for the time left.
- One main button. With `options` or an `action_menu` it opens a menu instead.
- A close button under the pointer, and a footer with its own small button.
- Guests or event details add a taller view that opens on a click.
- Up to five at once. A sixth closes the oldest without an event.

Each press reports one event: accept, confirm, dismiss, option or footer. Running out of time reports timeout. `dismiss` and `dismiss_all` report nothing.

Windows doesn't draw or store these, so they don't appear in its notification centre and Do not disturb doesn't hide them.
