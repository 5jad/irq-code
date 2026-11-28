import math

def lcm(a, b):
    if a == 0 or b == 0:
        return 0
    v = a // math.gcd(a, b) * b
    if v > 2**64 - 1:
        raise ValueError("Overflow")
    return v
