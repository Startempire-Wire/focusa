"""Race the actual issuance SQL against a temporary SQLite database."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json
import re
import sqlite3
import tempfile

ROOT = Path(__file__).resolve().parents[1] / "docs/contracts"
source = (ROOT / "spec152e-edd-license-issuance.v1.php").read_text()
policy = json.loads((ROOT / "spec172-operator-lifetime.v2.json").read_text())["bundle_allocation"]
assert policy["sku"] in source
cap = policy["maximum_distinct_licenses"]
assert cap == 50
statements = [sql.replace("{$slots}", "slots") for sql in
              re.findall(r'->(?:exec|prepare)\("([^"]+)"\)', source) if "{$slots}" in sql]
create, lookup, insert = statements


def issue(identity):
    ids = dict(purchase=identity, item=identity, license=identity)
    db = sqlite3.connect(path, timeout=15)
    try:
        with db:
            db.execute("BEGIN IMMEDIATE")
            if db.execute(lookup, ids).fetchone():
                return "replay"
            db.execute("INSERT INTO licenses VALUES (?)", (identity,))
            if db.execute(insert, ids).rowcount != 1:
                raise OverflowError
            return "issued"
    except OverflowError:
        return "sold-out"
    finally:
        db.close()


with tempfile.TemporaryDirectory() as directory:
    path = Path(directory) / "race.sqlite"
    check = sqlite3.connect(path)
    check.execute(create)
    check.execute("CREATE TABLE licenses (id INTEGER PRIMARY KEY)")
    for holder in range(1, 5):
        assert issue(holder) == "issued"
    with ThreadPoolExecutor(max_workers=8) as pool:
        outcomes = list(pool.map(issue, range(5, 81)))
    assert outcomes.count("issued") == cap - 4
    assert outcomes.count("sold-out") == 30
    assert issue(1) == "replay"
    assert check.execute("SELECT COUNT(*) FROM licenses").fetchone() == (cap,)
    assert check.execute("SELECT COUNT(*), MAX(slot) FROM slots").fetchone() == (cap, cap)
    assert check.execute("SELECT edd_license_id FROM slots EXCEPT SELECT id FROM licenses").fetchall() == []
    check.close()
    print("PASS: 4 imports + 46 sales; replay at capacity; 30 excess transactions rolled back")
