"""Field-level ownership for managed properties."""


def choose(field, previous, current, desired, new_object, conflicts):
    if new_object or current == previous:
        return desired, desired
    if current == desired:
        return current, desired
    if desired == previous:
        return current, previous
    conflicts.append({"field": field, "previous": previous, "current": current, "desired": desired})
    return current, previous
