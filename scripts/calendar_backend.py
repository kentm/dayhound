"""Read calendar data through GOA without sending credentials to the UI."""

from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timezone
from email.utils import parsedate_to_datetime
from html import escape, unescape
from html.parser import HTMLParser
import json
import math
import random
import re
import sys
from threading import BoundedSemaphore, Lock
from time import monotonic, sleep, time
from urllib.error import HTTPError
from urllib.parse import quote, unquote, urlencode, urlsplit
from urllib.request import Request, urlopen
from zoneinfo import ZoneInfo

GOOGLE_API = "https://www.googleapis.com/calendar/v3/"
COLORS = ("#ad9cfa", "#63cfb8", "#f4ae75", "#81b9fb", "#ef94b8", "#d5c675")
LINK_TEXT = re.compile(r"""https://[^\s<>"']+""", re.IGNORECASE)
INVALID_URL_CHARS = re.compile(r"[\s\\\x00-\x1f\x7f]")
MEET_PATH = re.compile(r"/(?:[a-z]{3}-[a-z]{4}-[a-z]{3}|lookup/[a-zA-Z0-9-]{1,128})/?")
TEAMS_PATH = re.compile(r"/(?:l/meetup-join/[^/]+/[0-9]+|meet/[a-zA-Z0-9_-]+)/?")
ZOOM_PATH = re.compile(r"/(?:j/[0-9]+|my/[a-zA-Z0-9._-]+|wc/(?:join/[0-9]+|[0-9]+/join))/?")
GOOGLE_REQUEST_SPACING = 0.35
GOOGLE_RETRIES = 2
MAX_INLINE_RETRY_DELAY = 12


def google_retryable(error):
    if error.code in {429, 500, 502, 503, 504}:
        return True
    if error.code != 403:
        return False
    try:
        causes = json.load(error).get("error", {}).get("errors", [])
        return any(cause.get("reason") in {"rateLimitExceeded", "userRateLimitExceeded"} for cause in causes)
    except (TypeError, ValueError):
        return False


def retry_after(headers):
    value = headers.get("Retry-After") if headers else None
    if not value:
        return 0
    try:
        if value.isascii() and value.isdecimal():
            return int(value)
        until = parsedate_to_datetime(value)
        if until.tzinfo:
            return max(0, (until - datetime.now(timezone.utc)).total_seconds())
    except (ValueError, OverflowError):
        pass
    return 0


class GoogleDeferred(RuntimeError):
    pass


class GooglePacer:
    def __init__(self):
        self.slots = BoundedSemaphore(2)
        self.lock = Lock()
        self.next_request = 0.0
        self.blocked_until = 0.0
        self.deferred = False

    def wait_for_request_slot(self):
        while True:
            with self.lock:
                if self.deferred:
                    raise GoogleDeferred()
                now = monotonic()
                delay = max(self.next_request, self.blocked_until) - now
                if delay <= 0:
                    self.next_request = now + GOOGLE_REQUEST_SPACING
                    return
            sleep(delay)

    def request(self, request):
        with self.slots:
            for attempt in range(GOOGLE_RETRIES + 1):
                self.wait_for_request_slot()
                try:
                    with urlopen(request, timeout=12) as response:
                        return json.load(response)
                except HTTPError as error:
                    with error:
                        if not google_retryable(error):
                            raise
                        error.temporary = True
                        delay = max(retry_after(error.headers), 2 ** attempt + random.random())
                    defer = delay > MAX_INLINE_RETRY_DELAY or attempt == GOOGLE_RETRIES
                    with self.lock:
                        self.blocked_until = max(self.blocked_until, monotonic() + delay)
                        self.deferred = self.deferred or defer
                    if defer:
                        raise
        raise AssertionError("Google request retry loop ended without a result")

    def retry_after(self):
        if self.deferred:
            return max(1, math.ceil(self.blocked_until - monotonic()))
        return 0


def meeting_link(structured, *text_fields):
    candidates = [unescape(value.strip()) for value in structured if value]
    for field in text_fields:
        candidates.extend(match.rstrip(".,;:!)]}") for match in LINK_TEXT.findall(unescape(field or "")))
    for url in candidates:
        if len(url) > 3500 or INVALID_URL_CHARS.search(url):
            continue
        try:
            parsed = urlsplit(url)
            if parsed.scheme != "https" or "@" in parsed.netloc or parsed.port not in (None, 443):
                continue
        except ValueError:
            continue
        host = parsed.hostname or ""
        path = unquote(parsed.path)
        if parsed.fragment or INVALID_URL_CHARS.search(path) or {".", ".."}.intersection(path.split("/")):
            continue
        if host == "meet.google.com" and MEET_PATH.fullmatch(path):
            return {"provider": "meet", "url": url}
        if host in {"teams.microsoft.com", "teams.live.com", "teams.cloud.microsoft"} and TEAMS_PATH.fullmatch(path):
            return {"provider": "teams", "url": url}
        if (host in {"zoom.us", "zoomgov.com"} or host.endswith((".zoom.us", ".zoomgov.com"))) and ZOOM_PATH.fullmatch(path):
            return {"provider": "zoom", "url": url}
    return None


class DescriptionText(HTMLParser):
    def __init__(self):
        super().__init__()
        self.parts = []

    def handle_data(self, data):
        self.parts.append(data)

    def handle_starttag(self, tag, _attrs):
        if tag in {"br", "p", "div", "li"} and self.parts:
            self.parts.append("\n")


def google_description(value):
    parser = DescriptionText()
    parser.feed(value or "")
    parser.close()
    return "".join(parser.parts).strip()


def goa_property(proxy, name):
    value = proxy.get_cached_property(name)
    return value.unpack() if value is not None else None


def goa_accounts():
    import gi

    gi.require_version("Goa", "1.0")
    from gi.repository import Goa

    client = Goa.Client.new_sync(None)
    accounts = []
    for obj in client.get_accounts():
        account = obj.get_account()
        if account is None or obj.get_calendar() is None or goa_property(account, "CalendarDisabled"):
            continue
        account_id = goa_property(account, "Id")
        if account_id:
            accounts.append({
                "id": account_id,
                "label": goa_property(account, "PresentationIdentity") or account_id,
                "identity": goa_property(account, "Identity") or "",
                "provider": goa_property(account, "ProviderType"),
                "object": obj,
            })
    return client, accounts


def google_token(obj):
    account = obj.get_account()
    oauth = obj.get_oauth2_based()
    if oauth is None:
        raise RuntimeError("OAuth is unavailable for this account")
    for proxy in (account, oauth):
        proxy.set_default_timeout(10000)
    account.call_ensure_credentials_sync(None)
    token, _expires = oauth.call_get_access_token_sync(None)
    if not token:
        raise RuntimeError("GOA returned an empty access token")
    return token


def google_items(path, params, token, pacer=None):
    pacer = pacer or GooglePacer()
    seen = set()
    while True:
        request = Request(
            GOOGLE_API + path + "?" + urlencode(params),
            headers={"Authorization": f"Bearer {token}", "Accept": "application/json"},
        )
        page = pacer.request(request)
        yield from page.get("items", ())
        next_page = page.get("nextPageToken")
        if not next_page:
            return
        if next_page in seen:
            raise RuntimeError("Calendar API repeated a page")
        seen.add(next_page)
        params = {**params, "pageToken": next_page}


def google_time(value, fallback_zone):
    stamp = datetime.fromisoformat(value["dateTime"])
    if stamp.tzinfo is None:
        stamp = stamp.replace(tzinfo=ZoneInfo(value.get("timeZone") or fallback_zone))
    return int(stamp.timestamp())


def include_organizer(attendees, organizer):
    if organizer is None or not attendees:
        return attendees
    for attendee in attendees:
        if organizer["email"] and attendee["email"].casefold() == organizer["email"].casefold():
            attendee["organizer"] = True
            break
    else:
        if not any(attendee["organizer"] for attendee in attendees):
            attendees.insert(0, organizer)
    return attendees


def google_attendee(person):
    return {
        "name": person.get("displayName") or "",
        "email": person.get("email") or "",
        "response": person.get("responseStatus") or "",
        "organizer": bool(person.get("organizer")),
        "optional": bool(person.get("optional")),
    }


def google_invitee(item, identity, primary):
    if not primary or item.get("status") == "cancelled":
        return None
    guests = item.get("attendees") or []
    # Google's "self" identifies the calendar copy, including an invited alias.
    matches = [p for p in guests if p.get("self")] or [
        p for p in guests if identity and (p.get("email") or "").casefold() == identity.casefold()
    ]
    organizer = item.get("organizer") or {}
    if len(matches) == 1:
        person = matches[0]
        address = person.get("email")
        if (address and not person.get("organizer") and not person.get("resource")
                and not organizer.get("self")
                and address.casefold() != (organizer.get("email") or "").casefold()):
            return person
    return None


def google_owned(calendar, account):
    identities = {value.casefold() for key in ("identity", "label") if (value := account.get(key))}
    return (calendar.get("accessRole") == "owner" and not calendar.get("deleted")
            and (bool(calendar.get("primary")) or (calendar.get("dataOwner") or "").casefold() in identities))


def google_event(item, fallback_zone, identity="", primary=False):
    if item.get("status") == "cancelled":
        return None
    start, end = item["start"], item["end"]
    if "date" in start:
        first = date.fromisoformat(start["date"])
        last = date.fromisoformat(end["date"])
        if first >= last:
            raise ValueError("Invalid all-day range")
        timing = {"kind": "all_day", "start": first.isoformat(), "end": last.isoformat()}
    else:
        first = google_time(start, fallback_zone)
        last = google_time(end, fallback_zone)
        if first > last:
            raise ValueError("Invalid timed range")
        timing = {"kind": "timed", "start": first, "end": last}
    conference = item.get("conferenceData") or {}
    video_links = [item.get("hangoutLink")]
    video_links.extend(
        point.get("uri") for point in conference.get("entryPoints", ())
        if point.get("entryPointType") == "video"
    )
    guests = item.get("attendees") or []
    organizer = item.get("organizer")
    invitee = google_invitee(item, identity, primary)
    editable = (item.get("etag") and not item.get("locked") and not item.get("recurrence")
                and item.get("eventType", "default") in {"default", "focusTime", "outOfOffice"}
                and ((organizer or {}).get("self") or (invitee and item.get("guestsCanModify"))))
    return dict(
        timing,
        id=item.get("id"),
        edit={"etag": item["etag"], "occurrence": bool(item.get("recurringEventId"))} if editable else None,
        title=item.get("summary") or "(Untitled event)",
        location=item.get("location") or "",
        description=google_description(item.get("description")),
        meeting=meeting_link(video_links, item.get("location"), item.get("description")),
        attendees=include_organizer(
            [google_attendee(person) for person in guests],
            dict(google_attendee(organizer), organizer=True) if organizer else None,
        ),
        attendees_omitted=bool(item.get("attendeesOmitted")),
        invitation={"email": invitee["email"], "recurrence_id": item.get("recurringEventId")} if invitee else None,
        declined=any(
            person.get("responseStatus") == "declined"
            and (
                (identity and (person.get("email") or "").casefold() == identity.casefold())
                or (primary and person.get("self"))
            )
            for person in guests
        ),
    )


def utc_string(stamp):
    return datetime.fromtimestamp(stamp, timezone.utc).isoformat(timespec="seconds")


def google_calendar_events(calendar, item, token, identity, request, pacer):
    skipped = 0
    try:
        instances = google_items(
            "calendars/" + quote(item["id"], safe="") + "/events",
            {
                "timeMin": utc_string(request["start"] - 86400),
                "timeMax": utc_string(request["end"] + 86400),
                "singleEvents": "true",
                "timeZone": "UTC",
                "maxResults": 250,
                "fields": (
                    "nextPageToken,items(id,etag,recurrence,recurringEventId,locked,guestsCanModify,eventType,"
                    "summary,start,end,status,location,description,hangoutLink,"
                    "conferenceData(entryPoints(entryPointType,uri)),organizer(email,displayName,self),"
                    "attendees(email,displayName,self,responseStatus,organizer,optional,resource),attendeesOmitted)"
                ),
            },
            token, pacer,
        )
        for instance in instances:
            try:
                event = google_event(
                    instance, item.get("timeZone") or request["zone"], identity, item.get("primary", False)
                )
            except (KeyError, TypeError, ValueError, OverflowError):
                skipped += 1
                continue
            if event is not None:
                calendar["events"].append(event)
    except HTTPError as error:
        calendar["events"].clear()
        calendar["error"] = f"Couldn’t load events (HTTP {error.code})."
        calendar["retain_cached"] = getattr(error, "temporary", False)
    except (OSError, ValueError, RuntimeError):
        calendar["events"].clear()
        calendar["error"] = "Couldn’t load events."
        calendar["retain_cached"] = True
    if skipped and not calendar["error"]:
        calendar["error"] = f"{skipped} event(s) had invalid date or time data."


def sync_google(account, result, request, pacer=None):
    pacer = pacer or GooglePacer()
    try:
        token = google_token(account["object"])
    except Exception:
        result["error"] = "Reconnect this Google account in Online Accounts."
        result["retain_cached"] = True
        return
    try:
        items = list(google_items(
            "users/me/calendarList",
            {
                "minAccessRole": "reader",
                "showHidden": "true",
                "maxResults": 250,
                "fields": "nextPageToken,items(id,summary,summaryOverride,backgroundColor,hidden,selected,timeZone,primary,accessRole,dataOwner)",
            },
            token, pacer,
        ))
    except HTTPError as error:
        result["error"] = f"Couldn’t list calendars (HTTP {error.code})."
        result["retain_cached"] = getattr(error, "temporary", False)
        return
    except (OSError, ValueError, RuntimeError):
        result["error"] = "Couldn’t list calendars."
        result["retain_cached"] = True
        return
    with ThreadPoolExecutor(max_workers=4) as pool:
        jobs = []
        for index, item in enumerate(items):
            if not item.get("id"):
                continue
            calendar = make_calendar(
                "google:" + account["id"] + ":" + item["id"],
                item.get("summaryOverride") or item.get("summary") or "Unnamed calendar",
                item.get("backgroundColor") or COLORS[index % len(COLORS)],
                not item.get("hidden", False) and item.get("selected", True),
                request,
            )
            calendar["writable"] = item.get("accessRole") in {"writer", "writerWithoutPrivateAccess", "owner"}
            calendar["owned"] = google_owned(item, account)
            result["calendars"].append(calendar)
            if calendar["enabled"]:
                future = pool.submit(
                    google_calendar_events, calendar, item, token, account.get("identity", ""), request, pacer
                )
                jobs.append((calendar, future))
        for calendar, job in jobs:
            try:
                job.result()
            except Exception:
                calendar["error"] = "Couldn’t load events."
                calendar["retain_cached"] = True


def make_calendar(key, label, color, default_enabled, request):
    return {
        "id": key,
        "label": label,
        "color": color,
        "enabled": request["visibility"].get(key, default_enabled),
        "events": [],
        "error": "",
    }


def eds_registry():
    import gi

    gi.require_version("EDataServer", "1.2")
    gi.require_version("ECal", "2.0")
    gi.require_version("ICalGLib", "4.0")
    from gi.repository import ECal, EDataServer, ICalGLib

    return EDataServer.SourceRegistry.new_sync(None), EDataServer, ECal, ICalGLib


def source_account(registry, source, extension):
    visited = set()
    while source and source.get_uid() not in visited:
        visited.add(source.get_uid())
        if source.has_extension(extension):
            return source.get_extension(extension).get_account_id()
        parent = source.get_parent()
        source = registry.ref_source(parent) if parent else None
    return None


def ical_date(value):
    return date(value.get_year(), value.get_month(), value.get_day())


def ical_meeting(component, ical):
    video_links = []
    for kind in (ical.PropertyKind.CONFERENCE_PROPERTY, ical.PropertyKind.URL_PROPERTY):
        prop = component.get_first_property(kind)
        while prop:
            video_links.append(prop.get_value_as_string())
            prop = component.get_next_property(kind)

    html_description = []
    kind = ical.PropertyKind.X_PROPERTY
    prop = component.get_first_property(kind)
    while prop:
        name = (prop.get_x_name() or "").upper()
        if name in {"X-MICROSOFT-SKYPETEAMSMEETINGURL", "X-MICROSOFT-ONLINEMEETINGCONFLINK"}:
            video_links.append(prop.get_value_as_string())
        elif name == "X-ALT-DESC":
            html_description.append(prop.get_value_as_string())
        prop = component.get_next_property(kind)

    return meeting_link(video_links, component.get_location(), component.get_description(), *html_description)


def ical_attendee(prop, address, organizer, ical):
    kinds = ical.ParameterKind
    name = prop.get_first_parameter(kinds.CN_PARAMETER)
    email = prop.get_first_parameter(kinds.EMAIL_PARAMETER)
    role = prop.get_first_parameter(kinds.ROLE_PARAMETER)
    partstat = prop.get_first_parameter(kinds.PARTSTAT_PARAMETER)
    if email:
        email_address = email.get_email()
    elif address and address.casefold().startswith("mailto:"):
        email_address = unquote(address[7:])
    else:
        email_address = ""
    responses = {
        ical.ParameterPartstat.ACCEPTED: "accepted",
        ical.ParameterPartstat.DECLINED: "declined",
        ical.ParameterPartstat.TENTATIVE: "tentative",
        ical.ParameterPartstat.NEEDSACTION: "needsAction",
        ical.ParameterPartstat.DELEGATED: "delegated",
    }
    return {
        "name": (name.get_cn() if name else "") or (address if not email_address else "") or "",
        "email": email_address or "",
        "response": responses.get(partstat.get_partstat(), "") if partstat else "",
        "organizer": organizer,
        "optional": bool(role and role.get_role() == ical.ParameterRole.OPTPARTICIPANT),
    }


def ical_attendees(component, ical):
    attendees = []
    kind = ical.PropertyKind.ATTENDEE_PROPERTY
    prop = component.get_first_property(kind)
    while prop:
        attendees.append(ical_attendee(prop, prop.get_attendee(), False, ical))
        prop = component.get_next_property(kind)
    organizer = component.get_first_property(ical.PropertyKind.ORGANIZER_PROPERTY)
    host = ical_attendee(organizer, organizer.get_organizer(), True, ical) if organizer else None
    return include_organizer(attendees, host)


def ical_event(component, start, end, ical, identity=""):
    if component.get_status() == ical.PropertyStatus.CANCELLED:
        return None
    if start.is_date():
        first, last = ical_date(start), ical_date(end)
        if last <= first:
            last = date.fromordinal(first.toordinal() + 1)
        timing = {"kind": "all_day", "start": first.isoformat(), "end": last.isoformat()}
    else:
        first = start.as_timet_with_zone(start.get_timezone())
        last = end.as_timet_with_zone(end.get_timezone())
        timing = {"kind": "timed", "start": first, "end": max(first, last)}
    attendees = ical_attendees(component, ical)
    mine = [a for a in attendees if identity and a["email"].casefold() == identity.casefold()]
    invitation = None
    if len(mine) == 1 and not mine[0]["organizer"] and any(a["organizer"] for a in attendees):
        rid = component.get_first_property(ical.PropertyKind.RECURRENCEID_PROPERTY)
        # Never offer an occurrence-level action on an unexpanded series master.
        if rid or not any(component.get_first_property(kind) for kind in
                          (ical.PropertyKind.RRULE_PROPERTY, ical.PropertyKind.RDATE_PROPERTY)):
            invitation = {"email": mine[0]["email"], "recurrence_id": rid.get_value_as_string() if rid else None,
                          "instance_start": start.as_timet_with_zone(start.get_timezone())}
    return dict(
        timing,
        id=component.get_uid() or None,
        title=component.get_summary() or "(Untitled event)",
        location=component.get_location() or "",
        description=component.get_description() or "",
        meeting=ical_meeting(component, ical),
        attendees=attendees,
        attendees_omitted=False,
        invitation=invitation,
        declined=bool(mine and mine[0]["response"] == "declined"),
    )


def eds_reply_identity(client, ecal, account):
    if client.is_readonly() or not client.check_save_schedules():
        return ""
    try:
        ok, address = client.get_backend_property_sync(ecal.BACKEND_PROPERTY_CAL_EMAIL_ADDRESS, None)
    except Exception:
        return ""
    identities = {str(account.get(key) or "").casefold() for key in ("identity", "label")}
    return address if ok and address and address.casefold() in identities else ""


def eds_calendar_events(calendar, source, ecal, ical, request, account):
    try:
        client = ecal.Client.connect_sync(source, ecal.ClientSourceType.EVENTS, 8, None)
        calendar["writable"] = not client.is_readonly()
        identity = eds_reply_identity(client, ecal, account)
        # Only floating times use the primary display zone. TZID and UTC times
        # keep the zone resolved by Evolution when it expands the occurrence.
        zone = ical.Timezone.get_builtin_timezone(request["zone"]) or ical.Timezone.get_utc_timezone()
        client.set_default_timezone(zone)
        skipped = 0

        def instance(component, start, end, *_):
            nonlocal skipped
            try:
                event = ical_event(component, start, end, ical, identity)
                if event is not None:
                    calendar["events"].append(event)
            except (TypeError, ValueError, OverflowError):
                skipped += 1
            return True

        client.generate_instances_sync(request["start"] - 86400, request["end"] + 86400, None, instance)
        if skipped:
            calendar["error"] = f"{skipped} event(s) had invalid date or time data."
    except Exception:
        calendar["error"] = "Couldn’t load events through Evolution Data Server."
        calendar["retain_cached"] = True


def sync_eds(results, request, accounts):
    if not results:
        return
    try:
        registry, eds, ecal, ical = eds_registry()
        sources = registry.list_enabled(eds.SOURCE_EXTENSION_CALENDAR)
    except Exception:
        for result in results.values():
            result["error"] = "Calendar discovery requires Evolution Data Server."
            result["retain_cached"] = True
        return
    for index, source in enumerate(sources):
        account_id = source_account(registry, source, eds.SOURCE_EXTENSION_GOA)
        if account_id not in results:
            continue
        extension = source.get_extension(eds.SOURCE_EXTENSION_CALENDAR)
        calendar = make_calendar(
            "eds:" + source.get_uid(), source.get_display_name(),
            extension.get_color() or COLORS[index % len(COLORS)], extension.get_selected(), request,
        )
        results[account_id]["calendars"].append(calendar)
        if calendar["enabled"]:
            eds_calendar_events(calendar, source, ecal, ical, request, accounts[account_id])
    for result in results.values():
        if not result["calendars"]:
            result["error"] = "No calendars were exposed through Evolution Data Server."


def sync(request):
    # Keep the client alive while its account proxies are in use.
    _client, accounts = goa_accounts()
    results = {
        account["id"]: {"id": account["id"], "label": account["label"], "calendars": [], "error": ""}
        for account in accounts
    }
    google = [account for account in accounts if account["provider"] == "google"]
    pacer = GooglePacer()
    with ThreadPoolExecutor(max_workers=3) as pool:
        jobs = [pool.submit(sync_google, account, results[account["id"]], request, pacer) for account in google]
        others = {account["id"]: account for account in accounts if account not in google}
        sync_eds({key: results[key] for key in others}, request, others)
        for job in jobs:
            job.result()
    return {
        "accounts": sorted(results.values(), key=lambda account: account["label"].casefold()),
        "error": "",
        "retry_after": pacer.retry_after(),
    }


def google_create(token, calendar, request, pacer):
    path = GOOGLE_API + "calendars/" + quote(calendar, safe="") + "/events"
    headers = {"Authorization": f"Bearer {token}", "Accept": "application/json"}
    payload = {
        "id": request["id"],
        "summary": request["title"],
        "description": escape(request["description"], quote=False),
        "location": request["location"],
        "start": {"dateTime": utc_string(request["start"])},
        "end": {"dateTime": utc_string(request["end"])},
    }
    try:
        item = pacer.request(Request(
            path + "?sendUpdates=none", data=json.dumps(payload).encode(), method="POST",
            headers={**headers, "Content-Type": "application/json"},
        ))
    except HTTPError as error:
        if error.code != 409:
            raise
        item = pacer.request(Request(path + "/" + request["id"], headers=headers))
        return check_replayed_event(google_event(item, "UTC"), request)
    return google_event(item, "UTC")


def google_update(account, calendar_id, request, pacer):
    headers = {"Authorization": "Bearer " + google_token(account["object"]), "Accept": "application/json"}
    key = quote(calendar_id, safe="")
    calendar = pacer.request(Request(GOOGLE_API + "users/me/calendarList/" + key, headers=headers))
    if calendar.get("id") != calendar_id or not google_owned(calendar, account):
        raise ValueError("This account no longer owns the calendar. Refresh the calendar.")
    path = GOOGLE_API + "calendars/" + key + "/events/" + quote(request["id"], safe="")
    item = pacer.request(Request(path, headers=headers))
    context = (calendar.get("timeZone") or "UTC", account["identity"], calendar.get("primary", False))
    current = google_event(item, *context)
    if (not current or current["id"] != request["id"] or not current["edit"]
            or current["kind"] != request["kind"]
            or current["edit"]["occurrence"] != request["edit"]["occurrence"]):
        raise ValueError("This event is no longer editable. Refresh and reopen it.")

    # Omit unchanged fields, including rich HTML notes and the original time zones.
    changes = {}
    for field, prop in (("title", "summary"), ("description", "description"), ("location", "location")):
        if request[field] != current[field]:
            changes[prop] = escape(request[field], quote=False) if field == "description" else request[field]
    for field in ("start", "end"):
        if request[field] != current[field]:
            changes[field] = ({"date": request[field]} if current["kind"] == "all_day" else
                              dict(item[field], dateTime=utc_string(request[field])))
    if not changes:
        return current
    if current["edit"]["etag"] != request["edit"]["etag"]:
        raise ValueError("This event changed after you opened it. Refresh and reopen it before editing.")
    updated = pacer.request(Request(
        path + "?sendUpdates=all", method="PATCH", data=json.dumps(changes).encode(),
        headers={**headers, "Content-Type": "application/json", "If-Match": current["edit"]["etag"]},
    ))
    if updated.get("id") != current["id"]:
        raise ValueError("Google Calendar didn’t confirm the edit. Refresh to check it.")
    return google_event(updated, *context)


def check_replayed_event(saved, request):
    if saved is None or any(
        saved[key] != request[key] for key in ("start", "end", "title", "location")
    ) or saved["description"].strip() != request["description"].strip():
        raise ValueError("An earlier save already exists with different details. Refresh the calendar to check it.")
    return saved


def eds_destination(account_id, calendar):
    registry, eds, ecal, ical = eds_registry()
    source = registry.ref_source(calendar)
    if (not source or not registry.check_enabled(source)
            or not source.has_extension(eds.SOURCE_EXTENSION_CALENDAR)
            or source_account(registry, source, eds.SOURCE_EXTENSION_GOA) != account_id):
        raise ValueError("This calendar is no longer available.")
    client = ecal.Client.connect_sync(source, ecal.ClientSourceType.EVENTS, 8, None)
    return client, ecal, ical


def eds_create(account_id, calendar, request):
    from gi.repository import GLib

    client, ecal, ical = eds_destination(account_id, calendar)
    if client.is_readonly():
        raise ValueError("You don’t have permission to create events on this calendar.")

    utc = ical.Timezone.get_utc_timezone()
    begin = ical.Time.new_from_timet_with_zone(request["start"], False, utc)
    end = ical.Time.new_from_timet_with_zone(request["end"], False, utc)
    component = ical.Component.new(ical.ComponentKind.VEVENT_COMPONENT)
    component.set_uid(request["id"])
    component.set_dtstamp(ical.Time.new_from_timet_with_zone(int(time()), False, utc))
    component.set_dtstart(begin)
    component.set_dtend(end)
    component.set_summary(request["title"])
    component.set_description(request["description"])
    component.set_location(request["location"])
    try:
        ok, uid = client.create_object_sync(component, ecal.OperationFlags.DISABLE_ITIP_MESSAGE, None)
        if not ok:
            return None
        if uid:
            component.set_uid(uid)
    except GLib.Error as error:
        if not error.matches(ecal.Client.error_quark(), ecal.ClientError.OBJECT_ID_ALREADY_EXISTS):
            raise
        ok, component = client.get_object_sync(request["id"], None, None)
        if not ok:
            return None
        return check_replayed_event(ical_event(component, component.get_dtstart(), component.get_dtend(), ical), request)
    return ical_event(component, component.get_dtstart(), component.get_dtend(), ical)


def google_respond(account, request, pacer):
    # Always write to the authenticated user's primary copy. On a shared copy
    # even a self-marked attendee can represent somebody else.
    path = GOOGLE_API + "calendars/primary/events/" + quote(request["id"], safe="")
    headers = {"Authorization": "Bearer " + google_token(account["object"]), "Accept": "application/json"}
    current = pacer.request(Request(path, headers=headers))
    invitation = request["invitation"]
    person = google_invitee(current, account["identity"], True)
    if (not person or current.get("recurrence") or current.get("id") != request["id"]
            or current.get("recurringEventId") != invitation.get("recurrence_id")
            or person["email"].casefold() != invitation["email"].casefold()):
        raise ValueError("This invitation has changed. Refresh the calendar and reopen it.")
    response = request["response"]
    if person.get("responseStatus") == response:
        return
    payload = {"attendeesOmitted": True, "attendees": [{"email": person["email"], "responseStatus": response}]}
    updated = pacer.request(Request(
        path + "?sendUpdates=all", method="PATCH", data=json.dumps(payload).encode(),
        headers={**headers, "Content-Type": "application/json", "If-Match": current["etag"]},
    ))
    confirmed = google_invitee(updated, account["identity"], True)
    if (not confirmed or confirmed["email"].casefold() != person["email"].casefold()
            or confirmed.get("responseStatus") != response or updated.get("id") != request["id"]):
        raise ValueError("Google Calendar didn’t confirm your response. Refresh to check it.")


def eds_respond(account, calendar, request):
    client, ecal, ical = eds_destination(account["id"], calendar)
    invitation = request["invitation"]
    identity = eds_reply_identity(client, ecal, account)
    if not identity or identity.casefold() != invitation["email"].casefold():
        raise ValueError("This calendar can’t send invitation responses for this account.")
    uid = request["id"]
    rid = invitation.get("recurrence_id")
    if rid:
        anchor = invitation["instance_start"]
        component = None

        def occurrence(candidate, _start, _end, *_):
            nonlocal component
            prop = candidate.get_first_property(ical.PropertyKind.RECURRENCEID_PROPERTY)
            if prop and prop.get_value_as_string() == rid:
                component = candidate.clone()
                return False
            return True

        client.generate_instances_for_uid_sync(uid, anchor - 86400, anchor + 86400, None, occurrence)
    else:
        ok, component = client.get_object_sync(uid, None, None)
        if not ok:
            component = None
    if not component or component.get_uid() != uid:
        raise ValueError("This invitation is no longer available. Refresh the calendar.")
    event = ical_event(component, component.get_dtstart(), component.get_dtend(), ical, identity)
    target = event and event["invitation"]
    if not target or target["recurrence_id"] != rid:
        raise ValueError("This invitation has changed. Refresh the calendar and reopen it.")
    kind = ical.PropertyKind.ATTENDEE_PROPERTY
    prop = component.get_first_property(kind)
    while prop:
        attendee = ical_attendee(prop, prop.get_attendee(), False, ical)
        if attendee["email"].casefold() == identity.casefold():
            if attendee["response"] == request["response"]:
                return
            status = getattr(ical.ParameterPartstat, request["response"].upper())
            prop.set_parameter(ical.Parameter.new_partstat(status))
            break
        prop = component.get_next_property(kind)
    else:
        raise ValueError("Your attendee entry is no longer on this invitation.")
    if rid:
        rid_prop = component.get_first_property(ical.PropertyKind.RECURRENCEID_PROPERTY)
        rid_prop.remove_parameter_by_kind(ical.ParameterKind.RANGE_PARAMETER)
        for kind in (ical.PropertyKind.RRULE_PROPERTY, ical.PropertyKind.RDATE_PROPERTY,
                     ical.PropertyKind.EXDATE_PROPERTY, ical.PropertyKind.EXRULE_PROPERTY):
            while rule := component.get_first_property(kind):
                component.remove_property(rule)
    reply = ical.Component.new_vcalendar()
    reply.set_method(ical.PropertyMethod.REPLY)
    reply.add_component(component)
    if not client.receive_objects_sync(reply, ecal.OperationFlags.CONFLICT_FAIL, None):
        raise ValueError("The calendar didn’t confirm your response. Refresh to check it.")


def write_event(request):
    pacer = GooglePacer()
    responding = request["operation"] == "respond"
    editing = request["operation"] == "update"
    try:
        if responding:
            if not request["id"] or request["response"] not in {"accepted", "declined", "tentative"}:
                raise ValueError("Invalid invitation response.")
        else:
            if editing and (not request.get("id") or not (request.get("edit") or {}).get("etag")):
                raise ValueError("Refresh and reopen this event before editing.")
            if editing and request.get("kind") == "all_day":
                begin, end = (date.fromisoformat(request[key]) for key in ("start", "end"))
            else:
                begin, end = request["start"], request["end"]
            if not request["title"].strip() or end <= begin:
                raise ValueError("Enter a title and an end time after the start time.")
            if not editing and not re.fullmatch(r"[0-9a-f]{32}", request["id"]):
                raise ValueError("Invalid event identifier.")
        _client, accounts = goa_accounts()
        account = next((account for account in accounts if account["id"] == request["account"]), None)
        if account is None:
            raise ValueError("Reconnect this account in GNOME Online Accounts.")
        key = request["calendar"]
        prefix = f'google:{account["id"]}:'
        if account["provider"] == "google" and key.startswith(prefix):
            calendar = key[len(prefix):]
            if responding:
                google_respond(account, request, pacer)
                return {"response": request["response"]}
            saved = (google_update(account, calendar, request, pacer) if editing else
                     google_create(google_token(account["object"]), calendar, request, pacer))
        elif account["provider"] != "google" and key.startswith("eds:"):
            if editing:
                raise ValueError("This calendar provider does not report calendar ownership to Dayhound.")
            if responding:
                eds_respond(account, key[4:], request)
                return {"response": request["response"]}
            saved = eds_create(account["id"], key[4:], request)
        else:
            raise ValueError("This calendar is no longer available.")
        if saved is None:
            raise ValueError("The calendar didn’t confirm the event. Retry to check the save.")
        return {"event": saved}
    except HTTPError as error:
        if error.code in {401, 403} and not getattr(error, "temporary", False):
            message = "Google Calendar denied the save. Check calendar permissions or reconnect the account."
        elif error.code in {404, 410, 412}:
            message = "The event or calendar has changed. Refresh and try again."
        else:
            message = "Google Calendar couldn’t confirm the save. Retry to check it."
        return {"error": message, "retry_after": pacer.retry_after()}
    except ValueError as error:
        return {"error": str(error)}
    except Exception:
        return {"error": "The calendar couldn’t confirm the save. Retry to check it."}


if __name__ == "__main__":
    request = json.load(sys.stdin)
    if request.get("operation") in {"create", "respond", "update"}:
        result = write_event(request)
    else:
        try:
            result = sync(request)
        except (ImportError, ValueError):
            result = {"accounts": [], "error": "Install the GNOME Online Accounts Python bindings."}
        except Exception:
            result = {"accounts": [], "error": "Couldn’t connect to GNOME Online Accounts. Check the desktop session and refresh."}
    json.dump(result, sys.stdout, separators=(",", ":"))
