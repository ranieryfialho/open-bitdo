# Reverse-engineering helpers

Small scripts used to derive the protocol notes in `docs/protocol/`. They read
the official Windows software from `ref/`, which is never committed.

- `clrmeta.py <assembly.dll> <TypeName>…`: native layout of .NET value types
  (field offsets and sizes from `FieldMarshal`/`ClassLayout`), recursing into
  nested structs. Used for the Ultimate 2 configuration image.
- `pe_exports.py <file.dll> <word>…`: addresses of matching DLL exports, to
  feed `objdump -d -M intel --start-address=…`.

Managed method bodies, call edges and P/Invoke rows come from REA
(`npx -y rea-agents@latest inspect-managed-members … --type …`).
- `dis.sh <addr> [span]`: disassemble one function of `8BitDoAdvance.dll`,
  following its export thunk (addresses in `docs/protocol/ultimate2.md`).
- `il.py <evidence.json> <Method>…`: IL of managed methods from REA evidence,
  with calls and fields resolved. Get the evidence with
  `npx -y rea-agents@latest inspect-managed-members "<dll>" --type <Type> --json --evidence_output out.json --detail summary --max-metadata-representation-bytes 2000000000`
  (the main assembly comes from `extract-artifact` on the app's .exe bundle).
