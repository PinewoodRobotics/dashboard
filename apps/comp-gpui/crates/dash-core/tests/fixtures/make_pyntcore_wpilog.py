import struct
import sys
import time

import ntcore
import wpiutil
import wpiutil.log as wl
import wpiutil.wpistruct as ws
from wpimath.geometry import Translation2d

out, expected_path = sys.argv[1], sys.argv[2]

w = wpiutil.DataLogWriter(out, "pyntcore cross-check")

t = 1_000_000
def ts():
    global t
    t += 1_234
    return t

wl.BooleanLogEntry(w, "d/bool", "", ts()).append(True, ts())
b2 = wl.BooleanLogEntry(w, "d/bool2", ts())
b2.append(False, ts())
wl.IntegerLogEntry(w, "d/int", ts()).append(-1234567890123, ts())
wl.FloatLogEntry(w, "d/float", ts()).append(1.25, ts())
wl.DoubleLogEntry(w, "d/double", ts()).append(-3.5e100, ts())
s = wl.StringLogEntry(w, "d/string", ts())
s.append("héllo", ts())
s.append("", ts())
r = wl.RawLogEntry(w, "d/raw", ts())
r.append(bytes(range(256)) + b"xyz", ts())
r.append(b"", ts())
wl.BooleanArrayLogEntry(w, "d/bool[]", ts()).append([True, False, True], ts())
ia = wl.IntegerArrayLogEntry(w, "d/int[]", ts())
ia.append([1, -2, 2**62], ts())
ia.append([], ts())
wl.FloatArrayLogEntry(w, "d/float[]", ts()).append([0.5, -0.25], ts())
wl.DoubleArrayLogEntry(w, "d/double[]", ts()).append([1e-300, 2.0], ts())
sa = wl.StringArrayLogEntry(w, "d/string[]", ts())
sa.append(["a", "", "ünï"], ts())
sa.append([], ts())
w.addStructSchema(Translation2d, ts())
st = w.start("d/struct", "struct:Translation2d", "", ts())
w.appendRaw(st, ws.pack(Translation2d(1.5, -2.0)), ts())
sta = w.start("d/struct[]", "struct:Translation2d[]", "", ts())
w.appendRaw(sta, ws.packArray([Translation2d(1, 2), Translation2d(3, 4)]), ts())

meta = w.start("d/meta", "double", '{"a":1}', ts())
w.appendDouble(meta, 7.0, ts())
w.setMetadata(meta, '{"b":2}', ts())
w.finish(meta, ts())

odd = w.start("d/odd", "weird:type", "", ts())
w.appendRaw(odd, b"\x01\x02", ts())
big = w.start("d/bigts", "int64", "", ts())
w.appendInteger(big, 5, 2**62 + 7)

inst = ntcore.NetworkTableInstance.create()
inst.startEntryDataLog(w, "/nt/", "NT:/nt/")
inst.startEntryDataLog(w, "/.schema/", "NT:/.schema/")
pubs = [
    inst.getBooleanTopic("/nt/bool").publish(),
    inst.getIntegerTopic("/nt/int").publish(),
    inst.getFloatTopic("/nt/float").publish(),
    inst.getDoubleTopic("/nt/double").publish(),
    inst.getStringTopic("/nt/string").publish(),
    inst.getRawTopic("/nt/raw").publish("raw"),
    inst.getBooleanArrayTopic("/nt/bool[]").publish(),
    inst.getIntegerArrayTopic("/nt/int[]").publish(),
    inst.getFloatArrayTopic("/nt/float[]").publish(),
    inst.getDoubleArrayTopic("/nt/double[]").publish(),
    inst.getStringArrayTopic("/nt/string[]").publish(),
    inst.getStructTopic("/nt/struct", Translation2d).publish(),
    inst.getStructArrayTopic("/nt/struct[]", Translation2d).publish(),
    inst.getStringTopic("/nt/json").publishEx("json", {}),
]
vals = [True, 42, 0.75, 9.5, "nt str", b"\x00\xff", [False, True], [7, -8], [1.5], [2.5, 3.5],
        ["x", "y"], Translation2d(5, 6), [Translation2d(7, 8)], '{"k":[1]}']
for p, v in zip(pubs, vals):
    p.set(v)
inst.flush()
time.sleep(0.5)
w.flush()
del pubs
ntcore.NetworkTableInstance.destroy(inst)
w.stop()
del w

reader = wl.DataLogReader(out)
assert reader.isValid()
entries = {}
lines = [f"header {reader.getExtraHeader().encode().hex()}"]

def f64(v):
    return "f" + struct.pack("<d", v)[::-1].hex()

for rec in reader:
    if rec.isStart():
        d = rec.getStartData()
        entries[d.entry] = [d.name, d.type, d.metadata]
        lines.append(f"start {d.entry} {d.name.encode().hex()} {d.type.encode().hex()} {d.metadata.encode().hex()}")
        continue
    if rec.isSetMetadata():
        d = rec.getSetMetadataData()
        entries[d.entry][2] = d.metadata
        lines.append(f"meta {d.entry} {d.metadata.encode().hex()}")
        continue
    if rec.isFinish():
        lines.append(f"finish {rec.getFinishEntry()}")
        continue
    name, typ, _ = entries[rec.getEntry()]
    if typ == "boolean":
        v = "true" if rec.getBoolean() else "false"
    elif typ == "int64":
        v = str(rec.getInteger())
    elif typ == "float":
        v = f64(rec.getFloat())
    elif typ == "double":
        v = f64(rec.getDouble())
    elif typ in ("string", "json"):
        v = "s" + rec.getString().encode().hex()
    elif typ == "boolean[]":
        v = "[" + ",".join("true" if x else "false" for x in rec.getBooleanArray()) + "]"
    elif typ == "int64[]":
        v = "[" + ",".join(str(x) for x in rec.getIntegerArray()) + "]"
    elif typ == "float[]":
        v = "[" + ",".join(f64(x) for x in rec.getFloatArray()) + "]"
    elif typ == "double[]":
        v = "[" + ",".join(f64(x) for x in rec.getDoubleArray()) + "]"
    elif typ == "string[]":
        v = "[" + ",".join("s" + x.encode().hex() for x in rec.getStringArray()) + "]"
    else:
        v = "r" + bytes(rec.getRaw()).hex()
    stamp = rec.getTimestamp()
    lines.append(f"value {rec.getEntry()} {stamp} {v}")

open(expected_path, "w").write("\n".join(lines) + "\n")
print(len(lines), "lines")
