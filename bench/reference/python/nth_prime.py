def nth_prime(n):
    if n == 0:
        raise ValueError("InvalidInput")
    found, k = 0, 1
    while found < n:
        k += 1
        if all(k % d for d in range(2, int(k ** 0.5) + 1)):
            found += 1
    return k
