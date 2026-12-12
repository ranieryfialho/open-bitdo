# 8BitDo Ultimate 2: HID protocol notes

Status: static analysis done for **battery** (the official software never reads
the Ultimate 2 battery) and for the **configuration image** (profiles: layout,
transport, read/write/save sequences). Hardware checks pending. Until a capture
confirms them, vendor commands are only reachable through read-only `o8 probe`
diagnostics; nothing writes to the controller.

Every fact below is labelled:
- **Observed**: seen on real hardware or in a capture (with the file name).
- **Derived**: read from static analysis of the official software.
- **Unknown**: still open.

## Device identity

| Mode | VID:PID | Interfaces / usage pages | Source |
|---|---|---|---|
| Wired (USB cable) | 2dc8:310b | interface 2, `ff7a` | Confirmed |
| 2.4G dongle | 2dc8:310b (0x6013 with no controller) | interface 2, `ff7a` | Confirmed |
| Bluetooth | 2dc8:6012 | gamepad | Confirmed (see "Bluetooth" below) |

The official app's `AdvanceSuper.Hid.VIDPID` table (Derived) names
**`PID_Ultimate2 = 0x6012`** and **`PID_Ultimate2RR = 0x6013`**. In that table
"RR" suffixes mark receivers, so 0x6013 is probably the 2.4G dongle. Related
entries: `PID_UltimateBT2 = 0x600f` (likely the Ultimate 2 *Bluetooth*
controller, handled by a different class), `PID_UltimateBT2C = 0x301a`,
`PID_Ultimate2_4 = 0x3012` (older Ultimate 2.4G). The app probably sees these
PIDs only in a configuration mode, and in XInput mode the controller may
enumerate under another vendor ID. `Model::identify` uses 0x6012/0x6013 with
`confirmed = false`.

To fill this table, connect the controller in each mode and run:

```sh
lsusb | grep -i 2dc8
o8 list --interfaces
for d in /sys/class/hidraw/hidraw*; do
  echo "$d: $(cat $d/device/uevent | grep HID_NAME)"
  xxd "$d/device/report_descriptor"
done
```

## Leads from the official software (Derived, unverified)

`8BitDoAdvance.dll` (native, Ultimate Software V2 v1.38) exports, among others:
`_GetBattery@4`, `FindHid`, `_getPID@4`, `_getCurrentPID@0`,
`_getUltimate2CurrentSlot@0`, `_getUltimate2Connect@0`, `_ANSI_CRC_16_Ultimate2@1592`.
This suggests the Ultimate 2 has its own command set with a CRC-16 checksum,
plus queries for the active profile slot and the connection mode.

`DriverLibrary.xml` documents `GetBattery(out chargeStatus, out batPer)`,
`GetFWVer()` and `GetDongleFWVer()`, but it seems to belong to the mouse
library; the layout may differ.

## Battery

### Request framing (Derived from `_GetBattery@4`, unverified on hardware)

Static analysis of `8BitDoAdvance.dll` (unprotected MSVC debug build;
`_GetBattery@4` at RVA 0x3cc26a, a jump thunk to 0x104139d0):

1. Builds a 64-byte buffer, zeroed, with `buf[0] = 0x06`.
2. The write helper (thunk 0x103c6662, body 0x10449530) prepends report ID
   **0x52** and calls `WriteFile(handle, report, 0x21)`. The output report is
   therefore 33 bytes: `52 06 00 00 … 00`.
3. Loop, up to **30** attempts:
   - `Sleep(5)`;
   - the read helper (thunk 0x103ba867, body 0x10447be0) does an overlapped
     `ReadFile` and waits **100 ms** (`WaitForSingleObject`, `CancelIo` on
     timeout), then copies the reply **without its first byte** (the input
     report ID, which is not checked);
   - if the read succeeded and payload byte 0 is `0x06`, the first **16**
     payload bytes go back to the caller and the function returns 1;
   - if the read timed out, the request is sent again.
4. Returns 0 after 30 attempts.

Write and read use two separate handles (globals 0x10c63a10 and 0x10c63a14),
both opened by `FindHid`. Which HID interface they point to is Unknown.

Implemented as `o8_protocol::ultimate2::Ultimate2::query` and exposed as
`o8 probe battery` (read-only).

### Who uses it (Derived with REA, managed analysis of v1.38)

REA extracted the .NET single-file bundle (`extract-artifact`) and inspected
`8BitDo Ultimate Software V2.dll` (`inspect-managed-native-boundaries`,
`inspect-managed-members`):

- The only P/Invoke for `GetBattery` is in
  `AdvanceSuper.ImageTools.SelectPlatformImage` (token 0x0600117c). Its only
  wrapper, `getBattery(List<ushort> pids, int i)` (0x0600117d), calls it when
  `pids[i]` is **0x5200 or 0x5209**, and returns the raw 64-byte buffer.
- **Nothing in the assembly calls `getBattery`**: no call edge among 125,843.
  The `0x06` battery command is dead code in v1.38.
- The battery UI that does work (`View_Pair.Pair68JPView.setBattery`) belongs to an
  8-slot pairing receiver. It reads percent values from a status report
  (`RefreshSuper`, bytes 15/21/27/33… for the slots) and draws 15 segments
  (`percent * 15 / 100`). That is not the Ultimate 2.
- The Ultimate 2 classes (`Advances.Ultimate2_4Advance2`, `AdvancesUI.Ultimate2_4Advance2UI`)
  call no battery function at all (table below).

**Conclusion:** the official app does not show the Ultimate 2 battery, so there
is no vendor battery command to copy. Remaining routes, to test on hardware:

1. **Kernel**: in Switch mode over Bluetooth, `hid-nintendo` reports battery
   under `/sys/class/power_supply`. open-bitdo already reads that (`o8 battery`).
   In XInput mode, `xpad` may do the same for some dongles. Unverified for the Ultimate 2.
2. **Input reports**: the level may be inside the normal gamepad report
   (Switch Pro reports carry a battery nibble). Needs a capture.
3. **`0x06` command**: may still answer on Ultimate 2 firmware; `o8 probe battery` checks it.

## Configuration image (Derived, unverified on hardware)

Implemented in `crates/protocol/src/ultimate2/image.rs`.

The managed class `Advances.Ultimate2_4Advance2` passes the struct
`custom_config_record_t_u2` by value to `_readUltimate2@4` / `_writeUltimate2@1592`.
Its field sizes come from the assembly's `FieldMarshal` rows (`ByValArray`
sizes), read with a small metadata reader because REA does not decode them.
The computed size, **1592 bytes (0x638)**, matches the native export's
argument size, and the read/write loops in the DLL use 0x638 as the total.

Everything is little-endian. Each section holds one record per slot (3 slots).

| Offset | Size | Field | Notes |
|---|---|---|---|
| 0x000 | 3×4 | `flag[3]` | per-slot marker; the app sets it to 0 when clearing a slot |
| 0x00c | 4 | `crc_value` | see "Image CRC" |
| 0x010 | 2 | `gamepad_mode` | selects the default button layout (below) |
| 0x012 | 2 | `cur_slot` | active slot; the app reads it live (`getUltimate2CurrentSlot`) before writing |
| 0x014 | 3×32 | `file_name` | profile name, UTF-16 big-endian, NUL padded (Confirmed) |
| 0x074 | 3×12 | `rumble` | `flag u32, zoom_out f32[2]` (left/right motor multiplier, 1.0 = unchanged) |
| 0x098 | 3×8 | `joystick` | `flag u32, range[2] {start u8, end u8}`; defaults 0..128 |
| 0x0b0 | 3×8 | `trigger` | same shape; the UI's percent × 255 / 100; defaults 0..255 |
| 0x0c8 | 3×8 | `special_feature` | `flag u32, featrue u32` (bit field from `HandleSpecial_feature`, not decoded) |
| 0x0e0 | 3×92 | `map_key` | `flag u32, key u32[22]` |
| 0x1f4 | 3×216 | `record_macro_fun` | `flag u32, total_cnt u8, pad 3, record[4]` of 52 bytes: `file_name[32], gamepad_mode u8, special_flag u8, max_steps u16, offset u16, pad 2, key_map u32, cycles_num u32, interval_ms u32` |
| 0x47c | 3×8 | `x_rumble` | `flag u32, range[2]`; defaults 1..100 |
| 0x494 | 3×12 | `sixaxis` | `flag u32, keys_map u32, trigger_mode u8, sensitivity u8, dead_compensate u8, mapping_type u8` |
| 0x4b8 | 3×12 | `dynamic` | light theme: `flag, color, bg_color` (u32) |
| 0x4dc | 3×16 | `hotwheel` | light theme: `flag, color, bg_color` (u32), `speed u8`, pad 3 |
| 0x50c | 3×100 | `single` | light theme: `flag u32, color u32[24]` |

**Section flags.** When the user changes a section, `saveCurrentConfig` sets its
`flag` to `enableFlag = 0x20200911` (a date, 2020-09-11). The gyro section
uses `notenableFlag = 0x20190000` when gyro is off. A cleared section has 0.

**Button codes** (`map_key.key[i]`, `BasicAdvanceUIData` constants) are bit
masks: Start 0x1, L3 0x2, R3 0x4, Select 0x8, X 0x10, Y 0x20, Right 0x40,
Left 0x80, Down 0x100, Up 0x200, L1 0x400, R1 0x800, B 0x1000, A 0x2000,
L2 0x4000, Home 0x8000, Menu 0x10000, R2 0x20000, Screenshot 0x400000,
Turbo 0x800000, Auto-turbo 0x1000000, P1 0x2000000, P2 0x4000000,
P3 0x200000, P4 0x40000000, P5 0x100000. Right-stick directions are
0x8000000 | 1/2/4/8 (up/down/left/right). "Invalid" is 0xFFFFFFFF.

**Default layout.** The app decides whether `map_key` is customised by
comparing it with a default array that depends on `gamepad_mode`:

| index | 0 | 1 | 2 | 3 | 4..11 | 12 | 13 | 14..17 | 18..21 |
|---|---|---|---|---|---|---|---|---|---|
| mode 0 | A | B | X | Y | L1 R1 L2 R2 L3 R3 Select Start | Screenshot | Home | Up Down Left Right | 0 |
| mode 1 | A | B | X | Y | (same) | Menu | Home | (same) | 0 |
| other | B | A | Y | X | (same) | Menu | Home | (same) | 0 |
| mode 3 | A | B | X | Y | (same) | Menu | Home | (same) | see below |

Indices 18–21 are the four extra inputs. The UI fills them from its key slots
27–30 (`readkey_map`), which are probably the back paddles and the extra
shoulder buttons. Which index is which physical button is Unknown, and so is
the meaning of each `gamepad_mode` value (mode 0 has a Screenshot key, so it is
probably Switch).

### Image CRC

`ANSI_CRC_16_Ultimate2` (0x103c7f76 → 0x1040f4f0) runs **CRC-16/MODBUS**
(reflected polynomial 0xA001, initial value 0xFFFF; the polynomial table is at
0x10c4c0a8) over **all 1592 bytes, crc field included**. The UI stores the
result, zero-extended, in `crc_value`. In `saveCurrentConfig` it computes the
CRC *before* filling in the gyro and light sections, so the stored value does
not cover the final image either. The firmware may well ignore it.
`ConfigImage::update_crc` copies the formula.

## Configuration transport (Derived, unverified on hardware)

Implemented in `crates/protocol/src/ultimate2/config.rs`; `o8 probe config`
runs the read path.

### Reports

Output (`send`, 0x103b4435 → 0x1040d290; write, 0x103b3cdd → 0x10448db0):
a 64-byte report written to handle 0x10c63a10:

```
81 04 <header 16> <payload ≤45> 00…           PIDs 0x6009 0x2028 0x6012 0x600f 0x600b 0x2062
81 nn 04 <header 16> <payload ≤45> 00…        any other PID; nn = 1 + 16 + payload length
```

Header (built at 0x10408bd0), little-endian:

| Offset | Type | Field |
|---|---|---|
| 0 | u16 | command |
| 2 | u16 | argument |
| 4 | u16 | payload length (clamped to 45) |
| 6 | u16 | CRC-16/MODBUS of the payload, only for PIDs 0x6006 0x3010 0x3011 0x6007 0x3109 0x6009 0x6012 0x600f 0x600b 0x2062 |
| 8 | u32 | total size of the transfer |
| 12 | u32 | offset of this chunk |

Input (read at 0x103ccfee → 0x104470b0, handle 0x10c63a14, `ReadFile` of 64
bytes with a 50 ms wait, report ID kept): the reply parser (0x1040bcd0)
accepts `buf[0] == 0x02`, `buf[1] == 0x04`, then a 16-byte header with
command **4** and, as argument, the command it answers. The length field
(low 16 bits) gives the number of data bytes at `buf[18..]`. Other input
reports are skipped, up to 10 per request.

0x6013 is not in either PID list, so the official app would use the
length-byte framing without a CRC for it, unless it normalises the PID first.
`Framing::for_pid` follows the lists.

### Commands

| cmd | arg | Meaning | Reply |
|---|---|---|---|
| 1 | 0 | write payload at `offset` (total 0x638) | cmd 4 / arg 1, length = bytes accepted |
| 2 | 0 | read `length` bytes at `offset` | cmd 4 / arg 2 with the data |
| 6 | 0x123 | save (commit) | cmd 4 / arg 6 |
| 7 | 0 or 1 | input reports off / on (`_Reportstate@8`) | none |
| 0x120 | 0 | "is a controller connected?" (`_getUltimate2Connect`) | cmd 4 / arg 0x120, data[0] = 1 |

Commands 6 and 7 are sent as a bare header (no CRC, all other fields 0).

Read requests carry no real data, but the official code still sends `length`
bytes from an uninitialised stack buffer as payload (MSVC debug builds fill it
with 0xCC), CRC included. open-bitdo sends the same 0xCC bytes.

### Sequences

- **Read image** (`_readUltimate2`, 0x10429100): loop over offsets 0..0x638,
  request `min(remaining, 45)` bytes with cmd 2 (total 0x638), read up to 10
  reports for the reply, advance by the reply's length. A chunk is abandoned
  after 30 failed requests. The data goes in at the app's own offset, and the
  reply's offset field is not checked. That is 36 requests in all. The managed
  `readAdvance` does not turn input reports off for this.
- **Current slot** (`_getUltimate2CurrentSlot`, 0x10423640): cmd 2, offset 0,
  length 0x14, **total 0x14**, 5 tries. Slot = data bytes 0x12–0x13. The
  managed wrapper sends cmd 7/0 before it and cmd 7/1 after it.
- **Write image** (`_writeUltimate2`, 0x10435a30): for each chunk of up to 45
  bytes, send cmd 1, `Sleep(10)`, read one report for the cmd 4 / arg 1
  acknowledgement, and advance by its length (30 failures abort). Then
  `Sleep(100)`, send cmd 6 / 0x123, and poll for the cmd 4 / arg 6
  acknowledgement for about 3 s.
- **Write one section** (`_writeUltimate2Sticks` and siblings, e.g.
  0x10436a50): the same loop, but over that slot's record only (sticks:
  offset `0x98 + slot*8`, 8 bytes, total still 0x638), then the same save.
  The managed wrappers send cmd 7/0 before and cmd 7/1 after.
- The managed `writeAdvance` first reads the live slot into `cur_slot`, then
  writes the whole image. The UI computes `crc_value` beforehand.

## Configuration functions (Derived, for later phases)

Ultimate 2 code in the official app → `8BitDoAdvance.dll` exports:

| Managed method (`Ultimate2_4Advance2`) | Native export |
|---|---|
| readAdvance / writeAdvance | `readUltimate2` / `writeUltimate2` (+ `getUltimate2CurrentSlot`) |
| getCurrentSlot | `getUltimate2CurrentSlot` |
| writeMapKey | `writeUltimate2MapKey` |
| writeSticks | `writeUltimate2Sticks` |
| writeTrigger | `writeUltimate2Trigger` |
| writeVibration | `writeUltimate2Vibration` |
| writesixaxis | `writeUltimate2sixaxis` |
| writeSpecial / writedynamic / writesingle / writehotwheel | `writeUltimate2Special` / `…dynamic` / `…single` / `…hotwheel` |
| readtheme / writetheme | `readUltimate2theme` / `writeUltimate2theme` |
| readMacro / writeMacro / writeMacroName | `ReadMacro`, `EraseMacro`, `WriteMacro`, `writeUltimate2MacroName` |
| WritePro3Name | `WriteUltimate2Name` |
| UI: saveCurrentConfig, writeFlag* | `ANSI_CRC_16_Ultimate2` (config checksum) |

The `_2_4` variants (`readUltimate2_4`, `writeUltimate2_4`, `ANSI_CRC_16_Ultimate2_4`,
a 2324-byte struct) belong to `Ultimate2_4Advance`, most likely the older
Ultimate 2.4G (`PID_Ultimate2_4 = 0x3012`, 20 keys in `readkey_map`).
`Ultimate2_4Advance2` matches the Ultimate 2: 22 keys, as `readkey_map` gives
for `PID_Ultimate2`, and 0x6012 appears in every framing list above.
Macro transfer (`ReadMacro`/`WriteMacro`/`EraseMacro`) and themes are not
analysed yet.

## Hardware checklist for the configuration

1. `o8 list --interfaces` in each mode: which PID and which interface (usage
   page ≥ 0xFF00?) appear.
2. `o8 probe config --save u2.bin`: does any interface answer? Does the image
   make sense (`o8 config show u2.bin`: names, sticks 0..128, triggers 0..255)?
3. Change one setting in the official app (Windows VM), then read again and
   diff, to confirm offsets and the button index ↔ physical button table.
4. Only after 1–3: try a write of one section and read it back.

## Capture procedure

1. Windows VM with the controller passed through over USB, official software installed.
2. On the Linux host: `sudo modprobe usbmon`, then capture the controller's bus with Wireshark.
3. In the official app, perform one action at a time (open the device page,
   battery refresh) and write down timestamps.
4. Save captures under `docs/protocol/captures/` (no personal data) and
   replay them in `o8-protocol` tests through a fake `Transport`.

## Hardware confirmation (2026-12-07)

**Confirmed** on a real Ultimate 2 Wireless over USB cable: VID 2dc8, **PID 0x310b**
("8BitDo Ultimate 2 Wireless Controller for PC"). Interface 1 is the standard
HID gamepad/keyboard/mouse; interface 2 is the vendor channel (usage page 0xff7a,
input report 2 and output report 0x81, 63 bytes). Configuration read works on
interface 2 with `Framing::Direct`; `Framing::Legacy` gets no reply. The image
read twice is byte-identical. Slot 0 holds a profile name in UTF-16BE (first noted here as LE, wrongly); slots 1
and 2 are erased (all 0xff). The image header CRC field reads 0xffffffff.
Battery query: no reply. Not yet tested: 2.4G receiver, Bluetooth.

### Button table, confirmed (2026-12-07)

Read with REA (`inspect-managed-members` on `8BitDo Ultimate Software V2.dll`,
type `BasicAdvanceUIData`) and checked against a table read from the controller.

- **Confirmed.** The constructor sets `KEY_A_MAP = 0x2000`, `KEY_B_MAP = 0x1000`,
  `KEY_X_MAP = 0x10`, `KEY_Y_MAP = 0x20`. `readkey_map` fills the 22 UI slots in
  order (types 11,12,13,14 = A,B,X,Y; 1..6 = L1 R1 L2 R2 L3 R3; 15,16 = Select,
  Start; 18 = Home at slot 13; 7..10 = Up Down Left Right; 27..30 = P1..P4) and
  looks each value up with `keyMapWith`, so a slot named A holds the bit of A.
- **Confirmed.** `AutoR2AndHome` calls `changeKey` for every PID except an old
  SN30 Pro HID: `KEY_R2_MAP = 0x8000` and `KEY_HOME_MAP = 0x20000` (the original
  values are the other way round). On the Ultimate 2, bit 0x8000 is **R2** and
  0x20000 is **Home**. `button::R2` and `button::HOME` use these values now.
- `handleXBOXABXY_write_key` swaps A<->B and X<->Y, but only for macro key
  records of PIDs Ultimate2_4, Ultimate_PC and UltimateBT. It does not touch
  the button table.
- The stored table of an Ultimate 2 in `gamepad_mode` 3 is the identity layout
  (A B X Y L1 R1 L2 R2 L3 R3 Select Start Menu Home Up Down Left Right). The
  `[B,A,Y,X]` default for other modes was Derived and is not in this code.
- Slots 18 and 19 (P1, P2) hold R3 (0x4) and L3 (0x2) in the factory table; 20 and
  21 hold 0. The identity values of P1..P4 are 0x2000000, 0x4000000, 0x200000,
  0x40000000. Unknown whether R3/L3 here is a real default.
- Evdev on the controller (USB, mode 3): bottom=SOUTH, right=EAST, left=BTN_X
  (0x133), top=BTN_Y (0x134), hat for the d-pad, Z and RZ for the triggers.

### First real section write (USB, PID 0x310b)

**Confirmed.** `cmd 1` (8 bytes at 0xa8, sticks of slot 2) followed by `cmd 6`
was accepted, and a later read shows the new bytes. Nothing else in the image
changed. The image CRC field (0xffffffff) was not updated; this does not tell
whether the firmware checks a CRC on full-image writes. Slot 2 was erased, so
whether the change affects behaviour was not tested. Over the 2.4G receiver
(PID 0x6013) the configuration read got no reply with either framing.

Undoing it (writing the old 8 bytes back) was also **Confirmed**: the image
read afterwards is byte-identical to the one read before the first write.

**Confirmed** effect (USB, active slot 0): with the left stick range at 17..70
instead of 17..128, the stick reaches full output at about half of its travel.
So `end` is the deflection that already counts as maximum, on a 0..128 scale.
`start` (presumably the dead zone) is not tested.

### When the official app writes

Derived (REA call edges of `8BitDo Ultimate Software V2.dll`): there is no
separate "write" step. `SticksView.up` calls `writeSticks`, `TriggerView.up`
calls `writeTrigger` (both on pointer release), and
`MappingSettingControllerDelegate` calls `writeMapKey` when a function is
chosen; the views also call `saveCurrentConfig`.

**Confirmed** button table writes (USB, slot 0, read back): choosing Home for
the Select key stored 0x00020000 (the swapped Home bit) and changed only those
bytes; L3+A stored 0x00002002; restoring returned an image identical to the
original. The effect when pressing the physical button was not checked.

### Extra buttons, order (2026-12-12)

Derived from the official app: `AxisMappingSetting.getKeyMapString` names
KEY_P1 (0x2000000) `PR`, P2 (0x4000000) `PL`, P3 (0x200000) `L4`, P4
(0x40000000) `R4`, and `readkey_map` fills slots 18..21 with P1..P4. The factory
table of a real controller holds R3 in slot 18 and L3 in slot 19, which fits
PR->R3 and PL->L3, with L4 and R4 unmapped. Not checked by pressing the buttons.

### 2.4G receiver (2026-12-12)

**Confirmed.** With the cable unplugged and the controller on, the receiver
enumerates as 2dc8:**310b** (same ID and interfaces as the cable) and the
configuration read and section writes work there with `Framing::Direct`
(sticks write+undo, button table write+undo, read back). With no controller
connected the receiver shows as 2dc8:6013 and does not answer. This replaces the
earlier note that reading failed over the receiver. Some earlier "USB cable"
results may have gone through the receiver. Bluetooth has no configuration channel (see below).

### Vibration (2026-12-12)

Derived from the official app: `VibrationView.up` calls `saveCurrentConfig` and
`writeVibration`; the slider is a level 0..5 (`(x - 20) / 60`) and
`skakeFloatWithLv` stores level * 0.2 in `rumble.zoom_out` (0.0..1.0). So the
range is 0..100% in six steps, not 0..200%. `saveCurrentConfig` also fills
`x_rumble.range` (XInput), which this app does not change.
**Confirmed** over the receiver: the 12-byte rumble record of slot 0 was written
(0.4, 0.6), read back and restored. The felt effect was not checked.

**Confirmed** by feel (over the receiver): lowering a motor's stored level makes
the rumble sent by the computer weaker.

### Profile name (2026-12-12)

**Confirmed**: 32 bytes per slot at 0x014, UTF-16 big-endian, NUL terminated
and padded. The app writes up to 15 units. Writing "Ação FPS" to slot 0 changed
only those bytes and it read back the same.

### Lights (2026-12-12)

The active mode is **not** in the configuration image.

- **Confirmed** (read back over the receiver): bare command `0x41` (argument 0)
  replies with the mode in data[0]; command `0x40` with the mode as argument
  sets it. Both use the `Direct` framing with the CRC of an empty payload.
- Modes (Derived, `LedView` handlers): 2 dynamic, 3 hotwheel, 4 custom, 5 off
  (6 on controller colour 2). 2, 3, 4 and 5 were written and read back.
- Colours are `0x00RRGGBB` (Derived). Hotwheel speed 1..15 (Derived,
  `ControllerSpeed`). `single.colors[0..12]` is the left ring, `[12..24]` the
  right one (Derived, `left*_Down`/`right*_Down`). What the LEDs actually show,
  and the physical order around each ring, were not checked.
- **Two colours** on dynamic and hotwheel (Derived, `LedView::writecolor`
  `modedy`/`modehot`): `color` is the official app's "Tracing RGB" (响应颜色,
  response colour), `bg_color` its "Background RGB". Black is off, so a black
  background lights up only in response and a black response colour goes dark
  on it. Both written and read back on the controller; what the firmware counts
  as input (buttons, sticks) was not observed.
- **No brightness field** in the Ultimate 2 light records. The official colour
  picker's lower slider (`ColorInformation::RenderBrush`, `opacity`) scales R,
  G and B before storing, and `SetColor` recovers it as `max(R,G,B)/255`
  (Derived). The app's "Intensidade" slider does the same.
- **Star button** on the controller (2026-12-12): the theme read back 3 and then
  4 as the owner stepped through the effects; on 4 they saw the stored custom
  colours, static. So the manual's "Rainbow Ring" is most likely the custom
  mode (the factory colours are mixed), and no other animation than the
  hotwheel is known. A rainbow preset was proposed and declined.

### Macros (2026-12-12)

A macro has two parts. Its record in the image (0x1f4, see the table above)
holds the name (UTF-16BE), trigger button (`key_map`), number of steps
(`max_steps`, at most 200), `cycles_num` and `interval_ms`; `total_cnt` counts
the records with steps (Derived, `Handle_Macros_Ultimate`).

The steps are in a separate memory, one 4096-byte area per macro at
`index * 4096`, four per profile. Commands, argument `gamepad_mode << 8 | slot`,
payload at most **32** bytes, input reports off around them:

| cmd | Meaning | offset | total | length |
|---|---|---|---|---|
| 0x102 | read (`_ReadMacro`) | address | bytes wanted | chunk, payload 0xCC |
| 0x103 | write (`_WriteMacro`) | address | end address | chunk |
| 0x104 | erase (`_EraseMacro`), bare header | address | 0 | 4096 |

- **Confirmed** (read over the receiver): 0x102 answers; on a controller with no
  macros all four areas of profile 1 read 0xff, the same twice.
- **Confirmed** (receiver): 0x104 erases one area and 0x103 writes it; the
  bytes read back the same in a later session, and nothing else in the areas or
  the configuration changed. Records written by the app read back too, and
  the owner saw a macro play on the controller. Not reported: what
  `cycles_num` and `interval_ms` do, and how accurate the step times are.

A step is 10 bytes, five little-endian u16 (Derived, `settingMacro`,
`MacroStep`): duration in ms (up to 60000), buttons (the low 16 bits of the
button codes), triggers (L2 high byte, R2 low byte, in `gamepad_mode` 3), left
stick and right stick (`y << 8 | x`, centre 0x7f7f, y downwards).

Repeat modes (Derived, `MacroSetting::save`): once is `cycles_num` 1 with
interval 0; "until pressed again" is 0xffffffff; a number of times is that
number; the last two use `interval_ms`. `key_map` is the identity bit of the
physical button (P1..P4 for the extra ones), and the button table is not
changed.

### Motion (2026-12-12)

The `sixaxis` record (Derived, `AxisView`): `mapping_type` 1 right stick, 2
left stick; `trigger_mode` 1 while held, 2 toggle; `keys_map` the identity bit
of the activation button (one of L1 R1 L2 R2 L3 R3 A B X Y, the d-pad and the
four extra ones; R2 or L2 by default for right or left); `sensitivity` 1..10;
`dead_compensate` 0..100. Off is flag 0x20190000 with button 0, trigger 0,
sensitivity 5, compensation 40, mapping 0. The tested controller had it on:
right stick while L4 is held. Each option was written and read back
(Confirmed for the bytes); the effect of the motion itself was not observed.

### D-input mode and the raw motion sensor (2026-12-12)

- **Confirmed** (receiver): turned on with B held, the controller is
  `2dc8:6012`, one gamepad interface with input report 1 (34 bytes) and output
  report 5 (rumble). No output report 0x81, so no configuration channel; our
  read attempt timed out and the controller dropped off right after.
- Turned on normally it is `0x310b` again.
- Report (layout from SDL's `SDL_hidapi_8bitdo.c`, gravity and rest values
  checked here): accelerometer x, y, z as i16 LE from byte 15 (4096 = 1 g),
  gyroscope x, y, z from byte 21 (32767 = 2000 deg/s). SDL 3 reports both at
  1000 Hz. The on-screen directions of the app's test page were not checked.
- Input in the same report (SDL's layout, not checked button by button here):
  byte 1 hat (0 up, clockwise), 2..5 sticks (centre 0x7f), 6 R2, 7 L2, 8..10
  buttons (L4/R4 in byte 10, PL/PR in byte 8), byte 14 bits 0..6 battery
  percent, bit 7 charging. The app does not show the battery yet.
- Rumble in D-input mode: the kernel exposes no force feedback; output report 5
  (`05, left, right, 0, 0`, as SDL sends it) on the hidraw node is what drives
  the motors. In the other mode evdev force feedback works.

### Creating and deleting profiles (2026-12-12)

A slot holds a profile when its marker at 0x000 is 0x20200911. The official
"delete" sets it to 0x20190000, zeroes the name and clears the sections
(Derived, `Delete_Down`). The app creates a profile by writing all twelve
records of the slot and the marker last; it deletes by writing the marker and
the name, leaving the records. **Confirmed** (receiver): both written and read
back, the other slots unchanged. The owner switched to a created profile
with the controller's own button and it worked.

### Battery on the configuration channel (2026-12-12)

The official app's firmware version query (header command 0x121, length 6, no
payload) answers six bytes on the receiver: `50 6e 00 00 00 01`. The app reads
version (bytes 1..2), beta (3) and colour (5) only. **Confirmed:** byte 0 is
the battery percent: it read 80 on the receiver and, once on the cable, rose
93, 94, 96, 97, 98 while charging. Bit 7 was **not** set while charging, so
this channel does not tell the charging state (the D-input report does).
The 0x06 command of
`_GetBattery` (above) stays unanswered.

## Bluetooth

**Confirmed** (2026-12-12, Ultimate 2 Wireless): the controller shows up as
2dc8:6012 on bus 0005, with the same input report as D-input (id 1, 34 bytes,
about 120 per second; battery in byte 14) and the same rumble output report 5.
Rumble was verified by the shake it caused on the controller's own motion
sensor. There is no vendor configuration collection.

**Confirmed** (2026-12-12): read-only queries sent over Bluetooth anyway get no
reply. Version (0x121), connected (0x120) and a read of the first 0x14 bytes,
three times each, in both framings (direct and with the length byte): only
input reports came back, and the controller stayed connected. The app therefore
never sends configuration commands there.

## Light mode "off"

`LedView.Close_ModeDown` writes theme 6 when the controller colour is 2 (a
special edition, "MM"), and 5 otherwise (**Derived**). A user's controller
read back 2 after 5 was written, which fits. The app writes 5 and, if it does
not stick, 6. Value 6 has not been tried on such a controller by us.
