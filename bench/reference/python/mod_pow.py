def mod_pow(base, exp, modulus):
    if modulus == 0 or modulus > 4294967296:
        raise ValueError("InvalidModulus")
    return pow(base, exp, modulus)
