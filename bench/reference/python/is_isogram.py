def is_isogram(s):
    seen = set()
    for c in s.lower():
        if "a" <= c <= "z":
            if c in seen:
                return False
            seen.add(c)
    return True
