def compare_versions(a_major, a_minor, b_major, b_minor):
    a, b = (a_major, a_minor), (b_major, b_minor)
    return (a > b) - (a < b)
