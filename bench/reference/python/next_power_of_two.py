def next_power_of_two(n):
    p = 1
    while p < n:
        p <<= 1
    if p >= 2**64:
        raise ValueError("Overflow")
    return p
