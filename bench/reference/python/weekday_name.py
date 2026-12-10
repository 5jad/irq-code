def _leap(y):
    return y % 4 == 0 and (y % 100 != 0 or y % 400 == 0)


def weekday_name(year, month, day):
    lengths = [31, 29 if _leap(year) else 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
    if not 1 <= year <= 9999 or not 1 <= month <= 12 or not 1 <= day <= lengths[month - 1]:
        raise ValueError("InvalidDate")
    y = year - 1
    days = y * 365 + y // 4 - y // 100 + y // 400 + sum(lengths[: month - 1]) + day - 1
    # 0001-01-01 was a Monday.
    return ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][days % 7]
