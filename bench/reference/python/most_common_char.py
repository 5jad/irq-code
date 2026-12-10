def most_common_char(s):
    if not s:
        raise ValueError("EmptyString")
    counts = {}
    for c in s:
        counts[c] = counts.get(c, 0) + 1
    return min(counts, key=lambda c: (-counts[c], ord(c)))
