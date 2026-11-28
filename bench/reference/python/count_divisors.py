def count_divisors(n):
    if n == 0:
        raise ValueError("InvalidInput")
    c, i = 0, 1
    while i * i <= n:
        if n % i == 0:
            c += 1 if i * i == n else 2
        i += 1
    return c
