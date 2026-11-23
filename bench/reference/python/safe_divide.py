def safe_divide(a, b):
    if b == 0:
        raise ValueError("DivisionByZero")
    q = abs(a) // abs(b)
    if (a < 0) != (b < 0):
        q = -q
    if q > 2**31 - 1:
        raise ValueError("Overflow")
    return q
