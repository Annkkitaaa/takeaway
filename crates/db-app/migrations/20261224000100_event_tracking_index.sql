-- A note whose event link is gone finds its event by calendar and tracking id. Without this
-- it walked the whole calendar, once per note, on every reload of the meeting list.
--
-- Safe to go back: it only adds an index, and it carries no "breaking" mark, so an older app
-- opens the library and keeps the index up to date without knowing about it.
CREATE INDEX idx_events_calendar_tracking
ON events(calendar_id, tracking_id_event)
WHERE deleted_at IS NULL AND tracking_id_event <> '';
