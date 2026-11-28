def triangle_kind(a, b, c):
    s = sorted((a, b, c))
    if s[0] == 0 or s[0] + s[1] <= s[2]:
        raise ValueError("NotATriangle")
    if a == b == c:
        return "equilateral"
    if a == b or b == c or a == c:
        return "isosceles"
    return "scalene"
