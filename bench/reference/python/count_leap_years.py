def count_leap_years(first, last):
    if first > last:
        raise ValueError("InvalidRange")

    def upto(y):  # leap years in 1..y
        return y // 4 - y // 100 + y // 400

    total = upto(last) - (upto(first - 1) if first >= 1 else 0)
    if first == 0:
        total += 1  # year 0 is divisible by 400
    return total
