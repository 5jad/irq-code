def sum_for_key(s, key):
    if s == "":
        return 0
    total = 0
    for entry in s.split(";"):
        if "=" not in entry:
            raise ValueError("InvalidFormat")
        name, value = entry.split("=", 1)
        body = value[1:] if value[:1] == "-" else value
        if name == "" or body == "" or not body.isdigit() or not body.isascii():
            raise ValueError("InvalidFormat")
        v = int(value)
        if not -(2**63) <= v < 2**63:
            raise ValueError("Overflow")
        if name == key:
            total += v
            if not -(2**63) <= total < 2**63:
                raise ValueError("Overflow")
    return total
