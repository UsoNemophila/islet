# Build assets/opencc/STPhrases.txt from OpenCC's full STPhrases.txt.
#
# islet converts with forward maximum matching: the longest phrase that
# starts here, else the character table (first candidate). Most of OpenCC's
# ~49k phrases come out the same character by character, so they only make
# the binary bigger. This keeps the phrases the converter needs: it drops the
# ones the character table already gets right, then adds back (until nothing
# changes) every dropped phrase the smaller table would now convert wrong.
#
# Usage: python tools/prune_opencc.py <full STPhrases.txt> assets/opencc/STPhrases.txt

import sys

def load(path):
    out = {}
    header = []
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.rstrip("\r\n")
            if not line or line.startswith("#"):
                if line.startswith("#"):
                    header.append(line)
                continue
            key, vals = line.split("\t", 1)
            out[key] = vals.split(" ")[0]
    return out, header

def convert(text, phrases, maxlen, chars):
    out = []
    i = 0
    while i < len(text):
        hit = None
        for n in range(min(maxlen, len(text) - i), 1, -1):
            v = phrases.get(text[i:i + n])
            if v is not None:
                hit = (n, v)
                break
        if hit:
            out.append(hit[1])
            i += hit[0]
        else:
            out.append(chars.get(text[i], text[i]))
            i += 1
    return "".join(out)

def main(full_path, out_path):
    chars, _ = load("assets/opencc/STCharacters.txt")
    full, header = load(full_path)
    kept = {k: v for k, v in full.items() if convert(k, {}, 1, chars) != v}
    while True:
        maxlen = max(len(k) for k in kept)
        missing = {k: v for k, v in full.items()
                   if k not in kept and convert(k, kept, maxlen, chars) != v}
        if not missing:
            break
        kept.update(missing)
    with open(out_path, "w", encoding="utf-8", newline="\n") as f:
        for h in header:
            f.write(h + "\n")
        f.write("# Pruned for islet by tools/prune_opencc.py (phrases the character table gets wrong)\n")
        for k in sorted(kept):
            f.write(f"{k}\t{kept[k]}\n")
    print(f"{len(full)} -> {len(kept)} phrases")

if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2])
