VALUES = {"I": 1, "V": 5, "X": 10, "L": 50, "C": 100, "D": 500, "M": 1000}


def canonical(n):
    parts = [("M", 1000), ("CM", 900), ("D", 500), ("CD", 400), ("C", 100), ("XC", 90),
             ("L", 50), ("XL", 40), ("X", 10), ("IX", 9), ("V", 5), ("IV", 4), ("I", 1)]
    out = ""
    for letters, value in parts:
        while n >= value:
            out += letters
            n -= value
    return out


def from_roman(s):
    if not s or any(c not in VALUES for c in s):
        raise ValueError("InvalidRoman")
    total = 0
    for i, c in enumerate(s):
        v = VALUES[c]
        if i + 1 < len(s) and VALUES[s[i + 1]] > v:
            total -= v
        else:
            total += v
    if not 1 <= total <= 3999 or canonical(total) != s:
        raise ValueError("InvalidRoman")
    return total
