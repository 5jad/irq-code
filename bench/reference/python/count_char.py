def count_char(s, c):
    if len(c) != 1:
        raise ValueError("InvalidChar")
    return s.count(c)
