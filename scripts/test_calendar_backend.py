import json
import unittest
from datetime import datetime
from email.message import Message
from io import BytesIO
from urllib.error import HTTPError
from unittest.mock import patch
from zoneinfo import ZoneInfo

import calendar_backend as backend


class GoogleCalendarTests(unittest.TestCase):
    def test_create_uses_selected_calendar_utc_times_and_stable_identifier(self):
        draft = {
            "id": "1234567890abcdef1234567890abcdef",
            "title": "Planning", "description": "A < B", "location": "Room 3",
            "start": 1796850300, "end": 1796853900,
        }
        item = {
            "id": draft["id"], "summary": "Planning", "description": "A &lt; B",
            "location": "Room 3", "start": {"dateTime": backend.utc_string(draft["start"])},
            "end": {"dateTime": backend.utc_string(draft["end"])},
        }
        with patch.object(backend.GooglePacer, "request", return_value=item) as request:
            event = backend.google_create("test-token", "work@example.invalid", draft, backend.GooglePacer())
        sent = request.call_args.args[0]
        self.assertEqual(sent.method, "POST")
        self.assertTrue(sent.full_url.endswith("/work%40example.invalid/events?sendUpdates=none"))
        self.assertEqual(json.loads(sent.data), item)
        self.assertEqual((event["id"], event["description"]), (draft["id"], draft["description"]))

    def test_conflict_retries_read_the_same_event_and_detect_changed_details(self):
        draft = {
            "id": "1234567890abcdef1234567890abcdef",
            "title": "Planning", "description": "", "location": "", "start": 1000, "end": 2000,
        }
        item = {
            "id": draft["id"], "summary": "Planning",
            "start": {"dateTime": backend.utc_string(1000)}, "end": {"dateTime": backend.utc_string(2000)},
        }
        with patch.object(backend.GooglePacer, "request", side_effect=[
            HTTPError("https://example.invalid", 409, "Conflict", None, BytesIO()), item,
        ]) as request:
            event = backend.google_create("test-token", "primary", draft, backend.GooglePacer())
        self.assertEqual(event["id"], draft["id"])
        self.assertEqual(request.call_args.args[0].get_method(), "GET")
        self.assertTrue(request.call_args.args[0].full_url.endswith("/" + draft["id"]))
        with self.assertRaisesRegex(ValueError, "different details"):
            backend.check_replayed_event(event, dict(draft, title="Changed"))

    def test_pacific_meeting_uses_the_explicit_offset(self):
        event = backend.google_event({
            "summary": "Pacific handoff",
            "start": {"dateTime": "2026-12-09T13:05:00-08:00"},
            "end": {"dateTime": "2026-12-09T14:05:00-08:00"},
        }, "UTC")
        sydney = datetime.fromtimestamp(event["start"], ZoneInfo("Australia/Sydney"))
        self.assertEqual(sydney.isoformat(), "2026-12-10T08:05:00+11:00")

    def test_google_offset_free_event_uses_its_named_zone(self):
        event_start = backend.google_time({
            "dateTime": "2026-07-08T15:30:00",
            "timeZone": "America/Los_Angeles",
        }, "Australia/Sydney")
        sydney = datetime.fromtimestamp(event_start, ZoneInfo("Australia/Sydney"))
        self.assertEqual(sydney.isoformat(), "2026-07-09T08:30:00+10:00")

    def test_all_day_event_keeps_civil_dates_and_exclusive_end(self):
        event = backend.google_event({
            "start": {"date": "2026-12-09"},
            "end": {"date": "2026-12-11"},
        }, "Australia/Sydney")
        self.assertEqual((event["kind"], event["start"], event["end"]), (
            "all_day", "2026-12-09", "2026-12-11",
        ))

    def test_conference_video_entry_takes_precedence_over_description(self):
        url = "https://meet.google.com/abc-defg-hij"
        event = backend.google_event({
            "start": {"date": "2026-12-09"},
            "end": {"date": "2026-12-10"},
            "conferenceData": {"entryPoints": [
                {"entryPointType": "phone", "uri": "tel:+12345"},
                {"entryPointType": "video", "uri": url},
            ]},
            "description": "Fallback https://zoom.us/j/00000000000",
        }, "UTC")
        self.assertEqual(event["meeting"], {"provider": "meet", "url": url})

    def test_video_link_in_html_description_preserves_escaped_query(self):
        url = "https://example.zoom.us/j/00000000000?pwd=example&from=calendar"
        self.assertEqual(backend.meeting_link(
            [], '<a href="https://example.zoom.us/j/00000000000?pwd=example&amp;from=calendar">Join</a>'
        ), {"provider": "zoom", "url": url})

    def test_only_direct_provider_meeting_links_are_recognized(self):
        for url in [
            "http://meet.google.com/abc-defg-hij",
            "https://meet.google.com.example.invalid/abc-defg-hij",
            "https://zoom.us@elsewhere.invalid/j/00000000000",
            "https://teams.microsoft.com/redirect?target=https://example.invalid",
            "https://teams.microsoft.com:8080/meet/123456",
            "https://zoom.us/my/%2e%2e",
        ]:
            with self.subTest(url=url):
                self.assertIsNone(backend.meeting_link([url]))

    def test_google_attendees_include_every_guest_and_mark_the_organizer(self):
        event = backend.google_event({
            "start": {"date": "2026-12-09"},
            "end": {"date": "2026-12-10"},
            "organizer": {"email": "host@example.invalid"},
            "attendees": [
                {"displayName": "Host", "email": "HOST@example.invalid", "responseStatus": "accepted"},
                {"displayName": "Guest", "email": "guest@example.invalid", "responseStatus": "tentative",
                 "optional": True},
                {"email": "last@example.invalid", "responseStatus": "needsAction"},
            ],
            "attendeesOmitted": True,
        }, "UTC")
        host, guest, last = event["attendees"]
        self.assertTrue(host["organizer"])
        self.assertEqual(guest["response"], "tentative")
        self.assertTrue(guest["optional"])
        self.assertEqual(last["email"], "last@example.invalid")
        self.assertTrue(event["attendees_omitted"])

    def test_multiple_pages_are_read_with_the_same_goa_token(self):
        def page(data):
            return BytesIO(json.dumps(data).encode())

        with patch.object(backend, "urlopen", side_effect=[
            page({"items": [{"id": "one"}], "nextPageToken": "second"}),
            page({"items": [{"id": "two"}]}),
        ]) as request:
            items = list(backend.google_items("users/me/calendarList", {}, "test-token"))
        self.assertEqual(items, [{"id": "one"}, {"id": "two"}])
        self.assertTrue(request.call_args.args[0].full_url.endswith("pageToken=second"))
        self.assertEqual(request.call_args.args[0].get_header("Authorization"), "Bearer test-token")

    def test_google_503_retries_with_backoff(self):
        clock = [50.0]
        delays = []

        def sleep(delay):
            delays.append(delay)
            clock[0] += delay

        unavailable = HTTPError("https://example.invalid", 503, "Unavailable", Message(), BytesIO())
        with (
            patch.object(backend, "monotonic", side_effect=lambda: clock[0]),
            patch.object(backend, "sleep", side_effect=sleep),
            patch.object(backend.random, "random", return_value=0.5),
            patch.object(backend, "urlopen", side_effect=[unavailable, BytesIO(b'{"items": []}')]) as request,
        ):
            self.assertEqual(list(backend.google_items("example", {}, "test-token")), [])
        self.assertEqual(request.call_count, 2)
        self.assertEqual(delays, [1.5])

    def test_google_retry_after_defers_the_other_calendars(self):
        headers = Message()
        headers["Retry-After"] = "120"
        limited = HTTPError(
            "https://example.invalid", 403, "Rate limited", headers,
            BytesIO(b'{"error": {"errors": [{"reason": "userRateLimitExceeded"}]}}'),
        )
        pacer = backend.GooglePacer()
        with patch.object(backend, "urlopen", side_effect=limited) as request:
            with self.assertRaises(HTTPError):
                list(backend.google_items("example", {}, "test-token", pacer))
            with self.assertRaises(backend.GoogleDeferred):
                list(backend.google_items("another", {}, "test-token", pacer))
        self.assertEqual(request.call_count, 1)
        self.assertGreaterEqual(pacer.retry_after(), 119)

    def test_accounts_keep_independent_visibility_for_shared_calendar(self):
        item = {"id": "shared@example.invalid", "summary": "Shared"}
        request = {
            "start": 1796780000, "end": 1796866400, "zone": "Australia/Sydney",
            "visibility": {"google:first:shared@example.invalid": False},
        }
        responses = [{"calendars": [], "error": ""}, {"calendars": [], "error": ""}]
        with patch.object(backend, "google_token", return_value="test-token"), patch.object(
            backend, "google_items", side_effect=lambda path, *_: iter([item]) if path.startswith("users/") else iter([])
        ):
            for id_, response in zip(("first", "second"), responses):
                backend.sync_google({"id": id_, "object": object()}, response, request)
        first, second = (response["calendars"][0] for response in responses)
        self.assertNotEqual(first["id"], second["id"])
        self.assertFalse(first["enabled"])
        self.assertTrue(second["enabled"])


class EvolutionCalendarTests(unittest.TestCase):
    def test_create_writes_utc_vevent_through_the_selected_eds_source(self):
        import gi
        from types import SimpleNamespace
        from unittest.mock import Mock
        gi.require_version("ECal", "2.0")
        gi.require_version("ICalGLib", "4.0")
        from gi.repository import ECal, ICalGLib

        source = Mock()
        registry = Mock()
        registry.ref_source.return_value = source
        client = Mock()
        client.is_readonly.return_value = False
        fake_ecal = SimpleNamespace(
            Client=Mock(), ClientSourceType=ECal.ClientSourceType, OperationFlags=ECal.OperationFlags,
        )
        fake_ecal.Client.connect_sync.return_value = client
        draft = {"id": "testuid", "title": "Planning", "description": "Notes",
                 "location": "Room 3", "start": 1796850300, "end": 1796853900}
        client.create_object_sync.return_value = (True, draft["id"])
        with (patch.object(backend, "eds_registry", return_value=(
                registry, SimpleNamespace(SOURCE_EXTENSION_CALENDAR="Calendar", SOURCE_EXTENSION_GOA="GOA"),
                fake_ecal, ICalGLib)),
              patch.object(backend, "source_account", return_value="account")):
            event = backend.eds_create("account", "source", draft)
        component = client.create_object_sync.call_args.args[0]
        self.assertTrue(component.get_dtstart().is_utc())
        self.assertEqual((event["start"], event["end"]), (draft["start"], draft["end"]))
        self.assertEqual((event["id"], event["description"], event["location"]),
                         (draft["id"], draft["description"], draft["location"]))

    def test_ical_conference_and_participants_survive_normalization(self):
        import gi
        gi.require_version("ICalGLib", "4.0")
        from gi.repository import ICalGLib as ICal

        url = "https://teams.microsoft.com/l/meetup-join/19%3ameeting_test%40thread.v2/0"
        calendar = ICal.Component.new_from_string("\r\n".join([
            "BEGIN:VEVENT", "UID:dayhound-test", "SUMMARY:Pacific handoff",
            "DTSTART:20261209T130500Z", "DTEND:20261209T140500Z",
            f"CONFERENCE;VALUE=URI;FEATURE=VIDEO:{url}",
            "ORGANIZER;CN=Meeting Host:mailto:host@example.invalid",
            "ATTENDEE;CN=Calendar Guest;PARTSTAT=DECLINED;ROLE=OPT-PARTICIPANT:mailto:guest@example.invalid",
            "ATTENDEE;CN=Second Guest:mailto:second@example.invalid",
            "END:VEVENT", "",
        ]))
        event = backend.ical_event(calendar, calendar.get_dtstart(), calendar.get_dtend(), ICal)
        self.assertEqual(event["meeting"], {"provider": "teams", "url": url})
        host, guest, second = event["attendees"]
        self.assertEqual(host["name"], "Meeting Host")
        self.assertTrue(host["organizer"])
        self.assertEqual((guest["response"], guest["optional"]), ("declined", True))
        self.assertEqual(second["email"], "second@example.invalid")

    def test_ical_outlook_alternate_description_is_used(self):
        import gi
        gi.require_version("ICalGLib", "4.0")
        from gi.repository import ICalGLib as ICal

        url = "https://teams.live.com/meet/1234567890?p=example"
        component = ICal.Component.new_from_string("\r\n".join([
            "BEGIN:VEVENT", "UID:dayhound-test",
            f'X-ALT-DESC;FMTTYPE=text/html:<a href="{url}">Join</a>',
            "END:VEVENT", "",
        ]))
        self.assertEqual(backend.ical_meeting(component, ICal), {"provider": "teams", "url": url})

    def test_ical_rrule_crosses_dst_and_preserves_the_pacific_wall_time(self):
        import gi
        gi.require_version("ECal", "2.0")
        gi.require_version("ICalGLib", "4.0")
        from gi.repository import ECal, ICalGLib as ICal

        calendar = ICal.Component.new_from_string("\r\n".join([
            "BEGIN:VEVENT", "UID:dayhound-test", "SUMMARY:Pacific handoff",
            "DTSTART;TZID=America/Los_Angeles:20261028T130500",
            "DTEND;TZID=America/Los_Angeles:20261028T140500",
            "RRULE:FREQ=WEEKLY;COUNT=2", "END:VEVENT", "",
        ]))
        occurrences = []

        def capture(component, start, end, *_):
            occurrences.append(backend.ical_event(component, start, end, ICal))
            return True

        self.assertTrue(ECal.recur_generate_instances_sync(
            calendar,
            ICal.Time.new_from_string("20261026T000000Z"),
            ICal.Time.new_from_string("20261106T000000Z"),
            capture, None,
            lambda tzid, *_: ICal.Timezone.get_builtin_timezone(tzid), None,
            ICal.Timezone.get_builtin_timezone("Australia/Sydney"), None,
        ))
        sydney = ZoneInfo("Australia/Sydney")
        self.assertEqual([datetime.fromtimestamp(item["start"], sydney).isoformat()
                          for item in occurrences], [
            "2026-10-29T07:05:00+11:00", "2026-11-05T08:05:00+11:00",
        ])


if __name__ == "__main__":
    unittest.main()
