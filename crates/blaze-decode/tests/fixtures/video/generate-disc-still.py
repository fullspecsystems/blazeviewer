"""Generate a one-picture Blu-ray menu stream with a separate clock PID."""
from pathlib import Path
import subprocess


def section_crc(data):
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ (0x04C11DB7 if crc >> 31 else 0)) & 0xFFFFFFFF
    return crc.to_bytes(4, "big")


stream = subprocess.check_output([
    "ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i",
    "testsrc2=size=1920x1080:rate=24000/1001", "-frames:v", "1", "-c:v",
    "mpeg2video", "-q:v", "4", "-mpegts_m2ts_mode", "1", "-f", "mpegts", "-",
])
packets = [bytearray(stream[i:i + 192]) for i in range(0, len(stream), 192)]
# Move the only PCR from the first picture's adaptation field into a
# clock-only packet on PID 0x1001. Replace a null packet to keep alignment.
pmt, video = packets[2:4]
assert pmt[9] == 2 and pmt[17:19] == bytes.fromhex("f011")
end = 12 + (int.from_bytes(pmt[10:12], "big") & 0xFFF)
assert section_crc(pmt[9:end]) == bytes(4)
pmt[17:19] = bytes.fromhex("f001")
pmt[end - 4:end] = section_crc(pmt[9:end - 4])
assert video[4:10] == bytes.fromhex("475011300750")
clock = video[:4] + bytes.fromhex("47100120b710") + video[10:16] + bytes([255]) * 176
video[9:16] = bytes([0x40]) + bytes([255]) * 6
assert packets[-1][5:7] == bytes.fromhex("1fff")
packets.insert(3, clock)
packets.pop()
Path(__file__).with_name("disc-still.m2ts").write_bytes(b"".join(packets))
