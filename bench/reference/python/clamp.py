def clamp(x, low, high):
    if low > high:
        raise ValueError("InvalidRange")
    return max(low, min(high, x))
