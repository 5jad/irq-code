def fib(n):
    a, b = 0, 1
    for _ in range(n):
        a, b = b, a + b
        if a > 2**32 - 1:
            raise ValueError("Overflow")
    return a
