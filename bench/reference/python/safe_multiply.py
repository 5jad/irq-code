def safe_multiply(a, b):
    v = a * b
    if v < -(2**63) or v > 2**63 - 1:
        raise ValueError("Overflow")
    return v
