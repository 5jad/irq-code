def tribonacci(n):
    a, b, c = 0, 0, 1
    for _ in range(n):
        a, b, c = b, c, a + b + c
        if a >= 2**64:
            raise ValueError("Overflow")
    return a
