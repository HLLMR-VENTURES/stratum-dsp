"""Edits the audio track header of a small MKV file made by ffmpeg, for the decoder fixtures.

Usage:
    python scripts/edit_mkv_fixture.py IN OUT [--void-default-duration] [--sampling-frequency HZ]

--void-default-duration replaces the track's DefaultDuration element with an EBML Void element
of the same size, so the file keeps its layout and the track has no frame duration.
--sampling-frequency rewrites the track's SamplingFrequency (a float of the same size) without
touching the codec data, so the header disagrees with the codec's real sample rate.

The CRC-32 elements of the edited masters are recomputed. See tests/fixtures/README.md.
"""

import argparse
import struct
import zlib

SEGMENT = 0x18538067
TRACKS = 0x1654AE6B
TRACK_ENTRY = 0xAE
AUDIO = 0xE1
DEFAULT_DURATION = 0x23E383
SAMPLING_FREQUENCY = 0xB5
CRC32 = 0xBF
VOID = 0xEC


def read_vint(b, pos, strip_marker):
    """An EBML variable-length integer at `pos`: (value, length in bytes)."""
    first = b[pos]
    length = 1
    while not first & (0x80 >> (length - 1)):
        length += 1
    value = first & (0xFF >> length) if strip_marker else first
    for i in range(1, length):
        value = (value << 8) | b[pos + i]
    return value, length


def children(b, start, end):
    """(id, element start, data start, data end) for each element in b[start:end]."""
    pos = start
    while pos < end:
        eid, id_len = read_vint(b, pos, False)
        size, size_len = read_vint(b, pos + id_len, True)
        data = pos + id_len + size_len
        if size == (1 << (7 * size_len)) - 1:  # unknown size: up to the parent's end
            size = end - data
        yield eid, pos, data, data + size
        pos = data + size


def find(b, start, end, eid):
    for child in children(b, start, end):
        if child[0] == eid:
            return child
    raise SystemExit(f"element {eid:#x} not found")


def update_crc(b, data, end):
    """Recomputes the CRC-32 element at the start of a master's data, if there is one."""
    first = next(children(b, data, end))
    if first[0] == CRC32:
        crc_data, crc_end = first[2], first[3]
        b[crc_data:crc_end] = struct.pack("<I", zlib.crc32(b[crc_end:end]))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("input")
    p.add_argument("output")
    p.add_argument("--void-default-duration", action="store_true")
    p.add_argument("--sampling-frequency", type=float)
    args = p.parse_args()

    b = bytearray(open(args.input, "rb").read())
    _, _, seg_data, seg_end = find(b, 0, len(b), SEGMENT)
    _, _, tracks_data, tracks_end = find(b, seg_data, seg_end, TRACKS)
    _, _, entry_data, entry_end = find(b, tracks_data, tracks_end, TRACK_ENTRY)

    if args.void_default_duration:
        _, start, _, end = find(b, entry_data, entry_end, DEFAULT_DURATION)
        # A Void element of the same total size: its ID, a 1-byte size, then zeros.
        size = end - start - 2
        assert 0 <= size < 127
        b[start:end] = bytes([VOID, 0x80 | size]) + bytes(size)

    if args.sampling_frequency is not None:
        _, _, audio_data, audio_end = find(b, entry_data, entry_end, AUDIO)
        _, _, data, end = find(b, audio_data, audio_end, SAMPLING_FREQUENCY)
        fmt = ">d" if end - data == 8 else ">f"
        b[data:end] = struct.pack(fmt, args.sampling_frequency)

    # Inner masters first: the outer CRC covers the inner ones.
    update_crc(b, entry_data, entry_end)
    update_crc(b, tracks_data, tracks_end)
    open(args.output, "wb").write(b)


if __name__ == "__main__":
    main()
