def longest_increasing_run(xs):
    best = 0
    run = 0
    previous = None
    for x in xs:
        run = run + 1 if previous is not None and x > previous else 1
        best = max(best, run)
        previous = x
    return best
