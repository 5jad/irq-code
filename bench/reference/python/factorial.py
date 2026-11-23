def factorial(n):
    acc = 1
    for i in range(2, n + 1):
        acc *= i
        if acc > 2**64 - 1:
            raise ValueError("Overflow")
    return acc
