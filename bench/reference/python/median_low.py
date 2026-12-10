def median_low(xs):
    if not xs:
        raise ValueError("EmptyList")
    s = sorted(xs)
    mid = len(s) // 2
    if len(s) % 2 == 1:
        return s[mid]
    return (s[mid - 1] + s[mid]) // 2
