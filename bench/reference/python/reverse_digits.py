def reverse_digits(n):
    v = int(str(n)[::-1])
    if v > 2**64 - 1:
        raise ValueError("Overflow")
    return v
