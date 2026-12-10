def is_power_of(n, base):
    if base < 2:
        raise ValueError("InvalidBase")
    if n == 0:
        return False
    while n % base == 0:
        n //= base
    return n == 1
