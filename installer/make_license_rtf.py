# -*- coding: utf-8 -*-
"""Convert license.txt (UTF-8) into a Unicode-safe RTF file for the MSI license dialog.

Usage: python make_license_rtf.py [license.txt] [license.rtf]
"""
import os
import sys


def esc(text):
    out = []
    for ch in text:
        cp = ord(ch)
        if ch == "\\":
            out.append("\\\\")
        elif ch == "{":
            out.append("\\{")
        elif ch == "}":
            out.append("\\}")
        elif ch == "\n":
            out.append("\\par\n")
        elif ch == "\r":
            continue
        elif cp < 128:
            out.append(ch)
        elif cp <= 0xFFFF:
            signed = cp if cp < 0x8000 else cp - 0x10000
            out.append("\\u%d?" % signed)
        else:
            # Surrogate pair for characters outside the BMP.
            cp -= 0x10000
            hi = 0xD800 + (cp >> 10)
            lo = 0xDC00 + (cp & 0x3FF)
            out.append("\\u%d?\\u%d?" % (hi - 0x10000, lo - 0x10000))
    return "".join(out)


def main():
    here = os.path.dirname(os.path.abspath(__file__))
    src = sys.argv[1] if len(sys.argv) > 1 else os.path.join(here, "license.txt")
    dst = sys.argv[2] if len(sys.argv) > 2 else os.path.join(here, "license.rtf")

    with open(src, "r", encoding="utf-8-sig") as f:
        text = f.read().replace("\r\n", "\n").replace("\r", "\n")

    lines = text.split("\n")
    body = []
    for line in lines:
        s = line.strip()
        if not s:
            body.append("\\par")
            continue
        # Title / section headings in bold, everything else normal.
        is_heading = (
            s.startswith("MIT License")
            or s.startswith("第三方组件说明")
            or s.startswith("BasaltManager 最终用户许可协议")
            or s.startswith("版本：")
            or (len(s) <= 24 and (s.startswith("一、") or s.startswith("二、") or s.startswith("三、")
                                  or s.startswith("四、") or s.startswith("五、") or s.startswith("六、")
                                  or s.startswith("七、") or s.startswith("八、")))
        )
        if s.startswith("MIT License") or s.startswith("BasaltManager 最终用户许可协议"):
            body.append("\\pard\\qc\\b\\fs28 %s\\b0\\fs18\\par" % esc(s))
        elif is_heading:
            body.append("\\pard\\b %s\\b0\\par" % esc(s))
        else:
            body.append("\\pard %s\\par" % esc(s))

    rtf = (
        "{\\rtf1\\ansi\\ansicpg936\\deff0"
        "{\\fonttbl{\\f0\\fnil\\fcharset134 Microsoft YaHei;}}"
        "\\viewkind4\\uc1\\pard\\lang2052\\f0\\fs18 "
        + "\n".join(body)
        + "}"
    )

    with open(dst, "w", encoding="ascii", newline="\n") as f:
        f.write(rtf)
    print("wrote %s (%d bytes)" % (dst, len(rtf)))


if __name__ == "__main__":
    main()
