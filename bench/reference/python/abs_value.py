def abs_value(x):
    if abs(x) > 2**31 - 1:
        raise ValueError("Overflow")
    return abs(x)
