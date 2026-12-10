def digit_sum_base(n, base):
    if base < 2 or base > 36:
        raise ValueError("InvalidBase")
    total = 0
    while n > 0:
        n, d = divmod(n, base)
        total += d
    return total
