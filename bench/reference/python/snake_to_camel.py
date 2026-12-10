import re


def snake_to_camel(s):
    if not re.fullmatch(r"[a-z0-9]+(_[a-z0-9]+)*", s):
        raise ValueError("InvalidName")
    first, *rest = s.split("_")
    return first + "".join(p[0].upper() + p[1:] for p in rest)
