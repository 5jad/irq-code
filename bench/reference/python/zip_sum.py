def zip_sum(a, b):
    if len(a) != len(b):
        raise ValueError("LengthMismatch")
    out = []
    for x, y in zip(a, b):
        if not -(2**63) <= x + y < 2**63:
            raise ValueError("Overflow")
        out.append(x + y)
    return out
