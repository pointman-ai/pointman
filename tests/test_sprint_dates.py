"""Sprint dates core keeps (projects.sprint_dates_problem; iobugs, thread 7376): the apps draw a sprint's
burn-up a day at a time, so a sprint is real days within 10 years of today, finishing on or after it starts,
however it's made (POST …/sprints or a team's cadence)."""

import datetime as dt

from messageboard.server import projects as pj


def test_a_sprint_is_real_days_within_ten_years_in_order():
    today = dt.date(2026, 10, 10)
    assert pj.sprint_dates_problem("2026-10-12", "2026-10-25", today) is None
    assert pj.sprint_dates_problem("2026-10-12", "2026-10-12", today) is None              # a one-day sprint
    assert pj.sprint_dates_problem("2016-10-10", "2036-10-10", today) is None              # the edges
    for start, finish in (("0001-01-01", "9999-12-31"), ("2016-10-09", "2016-10-20"), ("2036-10-01", "2036-10-11"),
                          ("2026-10-25", "2026-10-12"), ("2026-02-30", "2026-03-01"), ("12/10/2026", "2026-10-20"),
                          (None, "2026-10-20")):
        assert pj.sprint_dates_problem(start, finish, today), (start, finish)
    leap = dt.date(2024, 2, 29)                       # a today with no day 10 years on: up to 28 Feb 2034
    assert pj.sprint_dates_problem("2034-02-20", "2034-02-28", leap) is None
    assert pj.sprint_dates_problem("2034-02-20", "2034-03-01", leap)
