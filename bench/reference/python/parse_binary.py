def parse_binary(s):
    if s == "" or any(c not in "01" for c in s):
        raise ValueError("InvalidDigit")
    v = 0
    for c in s:
        v = v * 2 + (c == "1")
    if v >= 2**64:
        raise ValueError("Overflow")
    return v
