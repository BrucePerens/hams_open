#!/usr/bin/env python3
# Copyright © Bruce Perens K6BP. AGPL-3.0.
"""`/usr/bin/odoo` plus a log line for every SQL statement slower than HAMS_SLOW_SQL_MS (default 100).

Odoo has no slow-statement threshold of its own, and PostgreSQL's log is the shared server's. The line holds the statement
text with its placeholders, never the parameter values.
"""
import logging
import os
import sys
import time

import odoo.cli
import odoo.sql_db

SLOW_MARK = "SLOWSQL"
_logger = logging.getLogger("odoo.hams.slow_sql")
_threshold = float(os.environ.get("HAMS_SLOW_SQL_MS", "100")) / 1000.0
_execute = odoo.sql_db.Cursor.execute


def timed_execute(self, query, *args, **kwargs):
    start = time.monotonic()
    try:
        return _execute(self, query, *args, **kwargs)
    finally:
        elapsed = time.monotonic() - start
        if elapsed >= _threshold:
            text = getattr(query, "code", query)
            _logger.warning("%s %d ms %s", SLOW_MARK, elapsed * 1000, " ".join(str(text).split())[:600])


if sys.path and os.path.abspath(sys.path[0]) == os.path.dirname(os.path.abspath(__file__)):
    del sys.path[0]

if __name__ == "__main__":
    odoo.sql_db.Cursor.execute = timed_execute
    odoo.cli.main()
