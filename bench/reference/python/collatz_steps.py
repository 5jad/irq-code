def collatz_steps(n):
    if n == 0:
        raise ValueError("InvalidInput")
    steps = 0
    while n != 1:
        n = n // 2 if n % 2 == 0 else 3 * n + 1
        if n > 2**64 - 1:
            raise ValueError("Overflow")
        steps += 1
    return steps
