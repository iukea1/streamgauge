"""Draws the pictures in the README. Run: python docs/images/draw.py

Each picture has its own dark panel, so it reads the same in GitHub's light and dark themes. The
moving parts are CSS, which GitHub plays, and they stop for readers who ask for less motion.
"""

import html
import pathlib

HERE = pathlib.Path(__file__).parent
INK, DIM, PANEL, CARD, LINE = "#f0f8f6", "#a9cccb", "#08262e", "#0e3a45", "#2b6a76"
TEAL, CORAL, YELLOW, GREY = "#45c4b1", "#ff7d5e", "#ffcb3d", "#7d9aa0"

STYLE = f"""
text {{ font-family: ui-sans-serif, -apple-system, 'Segoe UI', Roboto, Helvetica, Arial, sans-serif; fill: {INK}; }}
.t {{ font-size: 25px; font-weight: 650; }}
.h {{ font-size: 20px; font-weight: 650; }}
.b {{ font-size: 17px; }}
.d {{ font-size: 17px; fill: {DIM}; }}
.m {{ font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; font-size: 16px; }}
.big {{ font-size: 34px; font-weight: 700; }}
.mid {{ text-anchor: middle; }}
.end {{ text-anchor: end; }}
@media (prefers-reduced-motion: reduce) {{ * {{ animation: none !important; }} }}
"""


def text(x, y, words, kind="b", color=None):
    fill = f' style="fill:{color}"' if color else ""
    return f'<text x="{x}" y="{y}" class="{kind}"{fill}>{html.escape(words)}</text>'


def lines(x, y, rows, kind="d", step=23, color=None):
    return "".join(text(x, y + i * step, row, kind, color) for i, row in enumerate(rows))


def box(x, y, w, h, stroke=LINE, fill=CARD, dash=False, width=2, r=10):
    extra = ' stroke-dasharray="7 6"' if dash else ""
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}" stroke="{stroke}" stroke-width="{width}"{extra}/>'


def arrow(points, color=DIM, dash=False):
    path = "M" + " L".join(f"{x} {y}" for x, y in points)
    extra = ' stroke-dasharray="7 6"' if dash else ""
    name = {DIM: "dim", TEAL: "teal", CORAL: "coral", YELLOW: "yellow"}[color]
    return f'<path d="{path}" fill="none" stroke="{color}" stroke-width="2.5"{extra} marker-end="url(#{name})"/>'


def save(name, height, title, body, style=""):
    heads = "".join(
        f'<marker id="{n}" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6.5" markerHeight="6.5" orient="auto"><path d="M0 0 L10 5 L0 10 z" fill="{c}"/></marker>'
        for n, c in {"dim": DIM, "teal": TEAL, "coral": CORAL, "yellow": YELLOW}.items()
    )
    svg = (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 {height}" role="img" aria-label="{html.escape(title)}">'
        f"<title>{html.escape(title)}</title><defs>{heads}</defs><style>{STYLE}{style}</style>"
        f'<rect width="800" height="{height}" rx="16" fill="{PANEL}"/>{body}</svg>\n'
    )
    (HERE / name).write_text(svg)


# ---- 1. The missed alert -----------------------------------------------------------------------


def missed_alert():
    body = text(32, 46, "One field goes missing. What happens to the alert?", "t")
    style = """
@keyframes flow { from { transform: translateX(0); } to { transform: translateX(210px); } }
@keyframes lose { 0% { transform: translate(0,0); opacity: 1; } 24% { transform: translate(196px,0); opacity: 1; } 25% { opacity: 0; } 31% { transform: translate(380px,0); opacity: 0; } 32% { opacity: 1; } 48%, 100% { transform: translate(500px,0); opacity: 0; } }
@keyframes hold { 0% { transform: translate(0,0); opacity: 1; } 24% { transform: translate(196px,0); opacity: 1; } 25% { opacity: 0; } 33% { transform: translate(352px,104px); opacity: 0; } 34%, 66% { transform: translate(352px,104px); opacity: 1; } 80% { transform: translate(520px,104px); opacity: 1; } 82%, 100% { transform: translate(520px,104px); opacity: 0; } }
@keyframes after { 0%, 78% { opacity: .25; } 84%, 100% { opacity: 1; } }
@keyframes fix { 0%, 52% { opacity: .25; } 60%, 100% { opacity: 1; } }
.flow { animation: flow 3s linear infinite; }
.lose { animation: lose 11s linear infinite; }
.hold { animation: hold 11s ease-in-out infinite; transform: translate(352px,104px); }
.after { animation: after 11s linear infinite; }
.fix { animation: fix 11s linear infinite; }
"""

    def lane(y):
        dots = "".join(f'<circle cx="{x}" cy="{30 + (i % 3 - 1) * 13}" r="6" fill="{GREY}"/>' for i, x in enumerate(range(-204, 226, 35)))
        return f'<svg x="24" y="{y}" width="226" height="60" overflow="hidden"><g class="flow">{dots}</g></svg>'

    def attack(y, kind):
        return f'<g class="{kind}"><circle cx="44" cy="{y + 30}" r="9" fill="{PANEL}" stroke="{CORAL}" stroke-width="4"/></g>'

    # Two answers
    body += box(16, 70, 768, 180, fill="none")
    body += text(34, 101, "Most tools: yes or no", "h")
    body += lane(126) + box(250, 114, 166, 84) + lines(333, 149, ["Is the user agent", "a key scanner?"], "b mid")
    body += arrow([(424, 156), (560, 156)]) + text(492, 144, "“no”", "d mid")
    body += text(576, 156, "0 alerts", "big") + text(576, 184, "Looks like a calm day.", "d")
    body += f'<circle cx="44" cy="225" r="7" fill="{PANEL}" stroke="{CORAL}" stroke-width="3.5"/>'
    body += text(62, 231, "The attack. Its user agent is missing, so it “does not match”.", "d")
    body += attack(126, "lose")

    # Three answers
    body += box(16, 266, 768, 250, fill="none", stroke=TEAL)
    body += text(34, 297, "Streamgauge: yes, no or unknown", "h", TEAL)
    body += lane(322) + box(250, 310, 166, 84, TEAL) + lines(333, 345, ["Is the user agent", "a key scanner?"], "b mid")
    body += arrow([(424, 352), (560, 352)]) + text(492, 340, "no", "d mid")
    body += text(576, 352, "Blind", "big", YELLOW) + text(576, 380, "on 33 of 12,241 events", "d")
    body += arrow([(333, 394), (333, 456), (358, 456)], YELLOW) + text(322, 440, "unknown", "d end", YELLOW)
    body += box(364, 430, 118, 52, YELLOW) + text(446, 462, "held", "d mid")
    body += arrow([(490, 456), (560, 456)], CORAL)
    body += '<g class="fix">' + text(364, 505, "field repaired: judge again", "d", YELLOW) + "</g>"
    body += '<g class="after">' + text(576, 460, "1 late alert", "big", CORAL) + text(576, 488, "with its original time", "d") + "</g>"
    body += attack(322, "hold")
    save("missed-alert.svg", 532, "A missing field hides an attack from a tool that answers yes or no. Streamgauge says it is blind, holds the event, and recovers the alert after a repair.", body, style)


# ---- 2. Three answers --------------------------------------------------------------------------


def three_answers():
    body = text(32, 46, "Where the third answer comes from", "t")
    checks = [
        ("eventSource", "is sts.amazonaws.com", "yes", TEAL),
        ("eventName", "is GetCallerIdentity", "yes", TEAL),
        ("userAgent", "contains trufflehog", "unknown", YELLOW),
    ]
    for i, (field, rest, answer, color) in enumerate(checks):
        y = 76 + i * 66
        body += box(32, y, 356, 52, color)
        body += text(48, y + 32, field, "m") + text(170, y + 32, rest, "d")
        body += f'<rect x="{400}" y="{y + 9}" width="92" height="34" rx="17" fill="{color}"/>' + text(446, y + 32, answer, "b mid", PANEL)
    body += text(48, 288, "The field is missing, and it", "d") + text(48, 311, "should have been there.", "d")
    body += f'<path d="M500 102 H524 V234 H500 M500 168 H524" fill="none" stroke="{DIM}" stroke-width="2.5"/>'
    body += arrow([(524, 168), (553, 168)]) + text(512, 92, "and", "d mid")
    body += box(560, 76, 218, 96, GREY) + text(574, 106, "SQL and most engines", "b") + lines(574, 131, ["Drop the event. It", "looks harmless."])
    body += box(560, 190, 218, 122, YELLOW) + text(574, 220, "Streamgauge", "b", YELLOW) + lines(574, 245, ["Holds the event, and", "says which field it", "is waiting for."])
    save("three-answers.svg", 340, "Two checks say yes and one says unknown. SQL drops the event. Streamgauge holds it.", body)


# ---- 3. How it works ---------------------------------------------------------------------------


def how_it_works():
    body = text(32, 46, "How one log file moves through", "t")
    cards = [
        (0, 0, "1  Land", ["The source writes a file", "to a bucket. Nothing else", "is needed to start work."], LINE),
        (1, 0, "2  Judge", ["Each rule answers yes,", "no or unknown, for every", "event in the file."], TEAL),
        (2, 0, "3  Record", ["One new object: alerts,", "held events, versions.", "Never changed later."], TEAL),
        (2, 1, "4  Compare", ["The source’s own list of", "files it sent, against the", "files that arrived."], YELLOW),
        (1, 1, "5  Answer", ["Rows, and a state: fired,", "quiet, blind or unproven.", "For people and agents."], CORAL),
        (0, 1, "6  Repair", ["Fix a field’s name. Only", "held events are judged", "again."], YELLOW),
    ]
    for col, row, title, words, color in cards:
        x, y = 24 + col * 258, 70 + row * 170
        body += box(x, y, 232, 128, color) + text(x + 16, y + 32, title, "h", color if color != LINE else INK) + lines(x + 16, y + 61, words)
    body += arrow([(258, 134), (280, 134)]) + arrow([(516, 134), (538, 134)])
    body += arrow([(656, 200), (656, 236)]) + arrow([(538, 304), (518, 304)]) + arrow([(280, 304), (260, 304)])
    body += arrow([(140, 238), (140, 219), (398, 219), (398, 203)], YELLOW, dash=True)
    save("how-it-works.svg", 392, "Land, judge, record, compare, answer, repair. A repair sends held events back to be judged.", body)


# ---- 4. Delivery list --------------------------------------------------------------------------


def delivery_list():
    body = text(32, 46, "Did every file arrive? Ask the source.", "t")
    body += box(24, 68, 366, 196) + text(42, 98, "What CloudTrail says it sent", "h")
    body += box(410, 68, 366, 196) + text(428, 98, "What is in the bucket", "h")
    for i in range(12):
        x, y = i % 6 * 55, 116 + i // 6 * 50
        lost = i == 8
        for left, missing in ((42, False), (428, lost)):
            color = YELLOW if lost else TEAL
            body += box(left + x, y, 42, 36, color, "none" if missing else CARD, missing, 2.5, 6)
            body += text(left + x + 21, y + 24, f"{i * 5:02}", "b mid", color if lost else INK)
    body += text(42, 244, "Its hourly digest names 12 files.", "d") + text(428, 244, "Eleven. The one from 06:40 is not here.", "d")
    body += box(24, 282, 752, 74, YELLOW)
    body += text(42, 312, "bucket-deleted:  0 alerts, blind", "h", YELLOW)
    body += text(42, 339, "“1 file sent by the source but never received.” That is an 8% dip in volume.", "d")
    save("delivery-list.svg", 380, "CloudTrail's hourly digest names twelve files. Eleven arrived, so the rule is blind, not quiet.", body)


# ---- 5. AWS ------------------------------------------------------------------------------------


def aws():
    body = text(32, 46, "On AWS: one queue, one function, one bucket", "t")

    def node(x, y, title, words, color=LINE, w=164):
        return box(x, y, w, 92, color) + text(x + 14, y + 31, title, "h", color if color != LINE else INK) + lines(x + 14, y + 57, words, step=22)

    body += node(24, 72, "CloudTrail", ["log files, and an", "hourly digest"])
    body += node(218, 72, "Log bucket", ["yours, or a new", "one. Only read"])
    body += node(412, 72, "EventBridge", ["says that a file", "has landed"])
    body += node(606, 72, "SQS queue", ["tries again, and", "keeps failures"], w=178)
    body += arrow([(190, 118), (214, 118)]) + arrow([(384, 118), (408, 118)]) + arrow([(578, 118), (602, 118)])
    body += arrow([(688, 164), (688, 207)])
    body += node(606, 212, "Lambda worker", ["judges the file.", "Keeps no state"], TEAL, 178)
    body += node(312, 212, "Ledger bucket", ["create-only: no", "overwrite, no delete"], TEAL, 200)
    body += arrow([(604, 258), (516, 258)], TEAL)
    body += arrow([(320, 164), (320, 186), (640, 186), (640, 207)], DIM, dash=True) + text(456, 204, "reads the file", "d mid")
    body += node(24, 212, "People, agents", ["gauge ask", "read-only policy"], CORAL, 200)
    body += arrow([(312, 258), (229, 258)], CORAL)
    body += node(312, 352, "SNS topic", ["alerts and alarms, to", "mail, chat or pager"], CORAL, 200)
    body += arrow([(412, 304), (412, 347)], CORAL) + text(424, 334, "new alert", "d")
    body += node(606, 352, "CloudWatch", ["held, missing or", "unreadable: alarm"], YELLOW, 178)
    body += arrow([(688, 304), (688, 347)], YELLOW) + arrow([(604, 398), (517, 398)], YELLOW)
    body += lines(24, 376, ["No database, no scheduler,", "no cluster. When nothing", "lands, nothing runs."], "d")
    save("aws.svg", 470, "CloudTrail writes to a log bucket. EventBridge puts a message on a queue. A Lambda worker judges the file and adds to a create-only ledger bucket. New alerts and alarms go to an SNS topic.", body)


for draw in (missed_alert, three_answers, how_it_works, delivery_list, aws):
    draw()
