"""il.py <rea-evidence.json> <MethodName>...

Print the IL anchors of the named methods from REA `inspect-managed-members`
evidence, with call targets and field names resolved.
"""
import json, sys

d = json.load(open(sys.argv[1]))
n = d["records"][0]["normalized_result"]
calls = {(e["caller_token"], e["il_offset"]): e["target_declaring_type"].split(".")[-1] + "::" + e["target_name"] for e in n["call_edges"]}
flds = {(e["method_token"], e["il_offset"]): e["field_declaring_type"].split(".")[-1] + "::" + e["field_name"] for e in n["field_accesses"]}
for m in n["methods"]:
    if m["name"] not in sys.argv[2:]:
        continue
    print(f"=== {m['declaring_type']}.{m['name']} il={m['body'].get('il_size')}")
    for a in m["body"]["anchors"]:
        k = (m["token"], a["il_offset"])
        op = calls.get(k) or flds.get(k) or a["operand"]
        print(f"  {a['il_offset']:5} {a['opcode']:<12} {'' if op is None else op}")
