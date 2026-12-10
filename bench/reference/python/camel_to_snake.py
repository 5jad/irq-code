def camel_to_snake(s):
    out = []
    for i, c in enumerate(s):
        if c.isascii() and c.isupper():
            if i:
                out.append("_")
            out.append(c.lower())
        else:
            out.append(c)
    return "".join(out)
