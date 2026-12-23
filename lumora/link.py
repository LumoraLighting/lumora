"""Check a Patch against a FixtureRegistry. Offline, standard library only."""


def unregistered_fixtures(patch, registry):
    """Return patched fixture IDs missing from `registry`, sorted by ID.

    Read-only: neither argument is modified. Fixture numbers are never used,
    so renumbering cannot change the result.
    """
    missing = []
    for fixture_id, _, _, _ in patch.entries():
        try:
            registry.number(fixture_id)
        except KeyError:
            missing.append(fixture_id)
    return sorted(missing)
