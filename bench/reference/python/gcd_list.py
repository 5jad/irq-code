from math import gcd


def gcd_list(xs):
    g = 0
    for x in xs:
        g = gcd(g, x)
    return g
