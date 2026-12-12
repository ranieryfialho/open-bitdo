# open-8bitdo

Open-source Linux manager for 8BitDo controllers (Rust workspace + Slint GUI),
modeled on the Windows-only "8BitDo Ultimate Software V2" v1.38, kept in `ref/`.
First target: the Ultimate 2. The owner writes in Portuguese.

- **Pending work and its order: `TODO.md`.** Read it first and tick items off there.
- Protocol notes: `docs/protocol/ultimate2.md`. Mark each fact Derived/Confirmed.
- Never commit or redistribute anything from `ref/` or `refs/`.
- The only config writes are the button, sticks, triggers, vibration, name, light and motion records (plus the light mode) (the app writes as soon as they change, as the official app does; `o8 write sticks`), all through `Manager::write_record` (backup first, one 8-byte record, read-back check, undo on mismatch). Confirmed on the real controller over USB (write and undo, TODO.md 2.5); the physical effect of the trigger and button writes is unconfirmed until TODO.md says so; other sections are not written yet.
- Creating or deleting a profile writes a whole slot (`Manager::create_profile` / `delete_profile`: backup, verified ranges, the slot marker last when creating and first when deleting; the profile in use cannot be deleted).
- Macros are the one other write: steps go to the macro memory (erase + write, whole area read back, old bytes saved first) and the record into the image (`Manager::save_macro`). Unlike the settings, the app writes a macro only when its "Gravar no controle" button is clicked.
- Build and check with `make test lint`. On immutable Fedora, run it inside the `open-8bitdo-dev` toolbox.
- Commit or push only when the owner asks.
- Look at the UI without a screen grabber: `tools/ui-shot.sh out.png O8_PAGE=2 profile.bin` (needs a debug build). The window follows the layout of the official app (dark, tabs, drawn controller with leader lines), in Portuguese; keep new text in Portuguese.
