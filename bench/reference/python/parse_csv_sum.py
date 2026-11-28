import re

def parse_csv_sum(s):
    total = 0
    for field in s.split(","):
        if not re.fullmatch(r"-?[0-9]+", field):
            raise ValueError("InvalidNumber")
        value = int(field)
        total += value
        if not -(2**63) <= value <= 2**63 - 1 or not -(2**63) <= total <= 2**63 - 1:
            raise ValueError("Overflow")
    return total
