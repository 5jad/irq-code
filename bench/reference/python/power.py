def power(base, exp):
    if exp < 0:
        raise ValueError("NegativeExponent")
    if exp == 0 or base == 1:
        return 1
    if base == 0:
        return 0
    if base == -1:
        return 1 if exp % 2 == 0 else -1
    acc = 1
    for _ in range(exp):
        acc *= base
        if not -(2**63) <= acc <= 2**63 - 1:
            raise ValueError("Overflow")
    return acc
