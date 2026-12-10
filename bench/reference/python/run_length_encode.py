def run_length_encode(s):
    out = []
    count = 0
    for i, c in enumerate(s):
        count += 1
        if i + 1 == len(s) or s[i + 1] != c:
            out.append(f"{count}{c}")
            count = 0
    return "".join(out)
