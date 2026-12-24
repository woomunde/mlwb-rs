"""Generate a minimal 32x32 .ico and .png icon for MLWB Tauri bundle."""
import struct, zlib, os

W = H = 32
# solid indigo-ish pixel (0x4F,0x46,0xE5)
BG = (0x4F, 0x46, 0xE5)

def make_png():
    # raw RGBA scanlines with filter byte
    rows = []
    for _ in range(H):
        row = bytearray([0])  # filter type 0
        for _ in range(W):
            row += bytes(BG + (0xFF,))
        rows.append(bytes(row))
    raw = b"".join(rows)
    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", W, H, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw))
    png += chunk(b"IEND", b"")
    return png

def make_ico(png_bytes):
    # wrap the 32x32 PNG inside a modern .ico container (PNG-in-ICO, Win7+)
    # ICONDIR
    header = struct.pack("<HHH", 0, 1, 1)  # reserved, type=1(ico), count=1
    # ICONDIRENTRY: width,height,colors,reserved,planes,bpp,bytesize,offset
    off = 6 + 16  # header(6) + entry(16)
    entry = struct.pack("<BBBBHHII", W, H, 0, 0, 1, 32, len(png_bytes), off)
    return header + entry + png_bytes

out_dir = os.path.join(os.path.dirname(os.path.abspath(__file__)), "icons")
os.makedirs(out_dir, exist_ok=True)
png = make_png()
with open(os.path.join(out_dir, "icon.png"), "wb") as f:
    f.write(png)
ico = make_ico(png)
with open(os.path.join(out_dir, "icon.ico"), "wb") as f:
    f.write(ico)
print("wrote", out_dir, os.listdir(out_dir))
