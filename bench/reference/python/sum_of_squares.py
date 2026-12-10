def sum_of_squares(n):
    v = n * (n + 1) * (2 * n + 1) // 6
    if v > 2**64 - 1:
        raise ValueError("Overflow")
    return v
