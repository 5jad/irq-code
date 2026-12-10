def is_armstrong(n):
    digits = [int(c) for c in str(n)]
    k = len(digits)
    return sum(d**k for d in digits) == n
