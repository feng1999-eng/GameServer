"""Synthetic game pose payloads. Tested with Python 3.9 and protobuf 5.29.6.
No sockets or file writes. Run: /usr/bin/python3 wire_sizes.py
"""
import json
import math
import struct
from google.protobuf import descriptor_pb2, descriptor_pool, message_factory

# Little-endian: slot, generation, x_cm, y_cm, facing, animation.
ROW = struct.Struct("<HHhhBB")
NAMES = ("slot", "gen", "x", "y", "dir", "anim")
F = descriptor_pb2.FieldDescriptorProto
SCALARS = (F.TYPE_UINT32, F.TYPE_UINT32, F.TYPE_SINT32, F.TYPE_SINT32,
           F.TYPE_UINT32, F.TYPE_UINT32)


def make_types():
    """Build both Protobuf schemas from descriptors to avoid needing protoc."""
    file = descriptor_pb2.FileDescriptorProto(name="wire_test.proto", syntax="proto3")
    pose = file.message_type.add(name="Pose")
    cols = file.message_type.add(name="Columns")
    for n, (name, typ) in enumerate(zip(NAMES, SCALARS), 1):
        pose.field.add(number=n, name=name, type=typ, label=F.LABEL_OPTIONAL)
        col = cols.field.add(number=n, name=name, type=typ, label=F.LABEL_REPEATED)
        col.options.packed = True
    batch = file.message_type.add(name="Batch")
    batch.field.add(number=1, name="poses", type=F.TYPE_MESSAGE, type_name=".Pose",
                    label=F.LABEL_REPEATED)
    cmd = file.message_type.add(name="Input")
    for n, (key, typ) in enumerate(zip(("tick","buttons","dx","dy"), SCALARS[:4]), 1):
        cmd.field.add(number=n, name=key, type=typ, label=F.LABEL_OPTIONAL)
    pool = descriptor_pool.DescriptorPool()
    pool.Add(file)
    return [message_factory.GetMessageClass(pool.FindMessageTypeByName(name))
            for name in ("Batch", "Columns", "Input")]


Batch, Columns, Input = make_types()


def scene(tick, count, changed, radius=8000):
    # Each 10th tick is the shared baseline. For the next 9 ticks only
    # the first 'changed' actors differ from it. Fixed roster in this sample.
    for i in range(1, count + 1):
        t = tick if i <= changed else tick - tick % 10
        yield (i, 1, (i * 791 + t * 13) % (2 * radius + 1) - radius,
               (i * 557 - t * 19) % (2 * radius + 1) - radius, (i * 43 + t) % 256, (i + t // 4) % 9)


def lengths(rows):
    obj = json.dumps([dict(zip(NAMES, r)) for r in rows], separators=(",", ":")).encode()
    arr = json.dumps(rows, separators=(",", ":")).encode()
    batch = Batch()
    for r in rows:
        batch.poses.add(**dict(zip(NAMES, r)))
    pb = batch.SerializeToString()
    columns = Columns()
    for key, values in zip(NAMES, zip(*rows)):
        getattr(columns, key).extend(values)
    packed = columns.SerializeToString()
    binary = b"".join(ROW.pack(*r) for r in rows)
    # Compare all restored fields, including defaults and negative coordinates.
    assert [tuple(j[k] for k in NAMES) for j in json.loads(obj)] == rows
    assert list(map(tuple, json.loads(arr))) == rows
    assert [tuple(getattr(v, k) for k in NAMES) for v in Batch.FromString(pb).poses] == rows
    col = Columns.FromString(packed)
    assert list(zip(*(getattr(col, k) for k in NAMES))) == rows
    assert list(ROW.iter_unpack(binary)) == rows
    return [len(x) for x in (obj, arr, pb, packed, binary)]


def room_out(payload, rate=10, guests=3):
    # Downstream only. 12-byte relay header per message, 8-byte state header;
    # each guest sends 20 inputs/s (8-byte body) forwarded once to the host.
    return guests * (rate * (payload + 12 + 8) + 20 * (12 + 8)) / 1000


def run():
    sizes = []
    for t in range(30000, 30100):
        inp = (t, 1 << (t % 10), (t*7) % 255 - 127, (t*31) % 255 - 127)
        pb = Input(tick=inp[0], buttons=inp[1], dx=inp[2], dy=inp[3]).SerializeToString()
        raw = struct.pack("<IHbb", *inp)
        obj = Input.FromString(pb)
        assert (obj.tick, obj.buttons, obj.dx, obj.dy) == inp == struct.unpack("<IHbb", raw)
        sizes.append(len(pb))
    print(f"Single input including tick, buttons and dx/dy, 100 samples: protobuf {sum(sizes)/len(sizes):.2f} B, fixed {len(raw)} B")
    sampled = [lengths(list(scene(t, 68, 68))) for t in range(100)]
    print("68 poses, 100 samples | mean B/frame | room application egress kB/s")
    for key, sizes in zip(("JSON objects", "JSON arrays", "Protobuf rows",
                           "Protobuf packed columns", "Fixed 10 B"), zip(*sampled)):
        mean = sum(sizes) / len(sizes)
        print(f"{key:26s} {mean:9.2f} {room_out(mean):9.3f}")
    for r in (8000, 30000):
        print(f"Delta comparisons, map half-width {r} cm: total, changed, mean packed B/frame, app kB/s, mean fixed B/frame, app kB/s")
        for n, k in ((68, 68), (68, 20), (504, 504), (504, 100)):
            measurements = []
            for t in range(100):
                current = list(scene(t, n, k, r))
                if t % 10 == 0:
                    anchor = current
                    rows = current
                else:
                    rows = [v for v, a in zip(current, anchor) if v != a]
                measurements.append(lengths(rows)[-2:])
                restored = anchor.copy()
                for row in rows:
                    restored[row[0] - 1] = row
                assert restored == current
            packed, fixed = (sum(col)/len(col) for col in zip(*measurements))
            print(f"{n:4d} {k:4d} {packed:9.2f} {room_out(packed):9.3f} {fixed:9.2f} {room_out(fixed):9.3f}")
    print("Fixed encoding: total, changed, mean pose B/frame, app kB/s, 30d at 3h/day GB")
    for count, changed in [(68, 20), (68, 68), (504, 504), (504, 100), (504, 0)]:
        sizes = []
        for t in range(100):
            current = list(scene(t, count, changed))
            if t % 10 == 0:
                baseline = current
                rows = current
            else:
                rows = [v for v, base in zip(current, baseline) if v != base]
                assert len(rows) == changed
            wire = b"".join(ROW.pack(*r) for r in rows)
            # Client rebuilds from the anchor, never from an intermediate delta.
            restored = baseline.copy()
            for r in ROW.iter_unpack(wire):
                restored[r[0] - 1] = r
            assert restored == current
            sizes.append(len(wire))
        mean = sum(sizes) / len(sizes)
        assert math.isclose(mean, (count + 9 * changed) * ROW.size / 10)
        rate = room_out(mean)
        print(f"{count:4d} {changed:4d} {mean:8.1f} {rate:9.3f} {rate*3*3600*30/1e6:9.3f}")
    print("All round trips OK. No WS/TLS/TCP/IP overhead, retries, events or downloads.")


if __name__ == "__main__":
    run()
