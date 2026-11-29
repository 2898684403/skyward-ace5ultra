#!/usr/bin/env python3
"""把 MiSansVF.ttf 子集化，保留 UI 文本 + GB2312 一级汉字 + ASCII。

lk 的 vendor_ramdisk 上限约 64 MB，全量 MiSans（20 MB）塞进去会黑屏，
子集化后 2.4 MB。UI 文案变更后重跑一次即可。

依赖：pip install fonttools
"""
import os

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(REPO, 'resources', 'fonts', 'MiSansVF.ttf')
OUT_DIR = os.path.join(REPO, 'resources', 'fonts')
CHARS_FILE = os.path.join(REPO, 'scripts', 'font-chars.txt')

chars = set()

# 1) UI 文本（所有语言包）
loc = os.path.join(REPO, 'crates', 'skyward-ui', 'locales')
for name in os.listdir(loc):
    if name.endswith('.toml'):
        with open(os.path.join(loc, name), encoding='utf-8') as fh:
            chars |= set(fh.read())
print('locales 字符: %d' % len(chars))

# 2) ASCII 可打印
chars |= {chr(i) for i in range(0x20, 0x7F)}

# 3) GB2312 一级汉字（3755 个常用字，覆盖中文文件名/分区名）
gb = 0
for hi in range(0xB0, 0xD8):
    for lo in range(0xA1, 0xFF):
        try:
            c = bytes([hi, lo]).decode('gb2312')
        except UnicodeDecodeError:
            continue
        chars.add(c)
        gb += 1
print('GB2312 一级汉字: %d' % gb)

# 4) 常用符号区
for r in [(0x2000, 0x206F), (0x2100, 0x214F), (0x2190, 0x21FF), (0x2600, 0x27BF),
          (0x3000, 0x303F), (0xFE00, 0xFE0F), (0xFF00, 0xFFEF)]:
    chars |= {chr(i) for i in range(r[0], r[1] + 1)}

text = ''.join(sorted(chars))
print('总字符数: %d' % len(text))
with open(CHARS_FILE, 'w', encoding='utf-8') as fh:
    fh.write(text)

from fontTools import subset  # noqa: E402

for label, extra in [('subset', []), ('subset-static', ['--instance=*'])]:
    out = os.path.join(OUT_DIR, 'MiSans-%s.ttf' % label)
    args = [
        SRC,
        '--text-file=%s' % CHARS_FILE,
        '--output-file=%s' % out,
        '--no-hinting',
        '--desubroutinize',
        '--drop-tables+=DSIG',
        '--layout-features=*',
        '--name-IDs=*',
        '--notdef-outline',
    ]
    try:
        subset.main(args)
        print('%-16s %8d bytes' % (label, os.path.getsize(out)))
    except Exception as e:
        print('%-16s failed: %s' % (label, e))
