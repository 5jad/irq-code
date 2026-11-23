def midpoint(a, b):
    s = a + b
    return abs(s) // 2 * (1 if s >= 0 else -1)
