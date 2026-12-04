"""Synthetic retail catalog and order generator shared by setup and simulation scripts."""
import random
from datetime import datetime, timezone
from decimal import Decimal

LOCATIONS: list[tuple[str, list[str]]] = [
    ("USA", ["Seattle", "Portland", "San Francisco", "Austin", "Chicago"]),
    ("Canada", ["Vancouver", "Toronto", "Montreal", "Calgary"]),
    ("Netherlands", ["Amsterdam", "Utrecht", "Delft", "Rotterdam"]),
    ("Germany", ["Berlin", "Munich", "Hamburg", "Frankfurt"]),
    ("UK", ["London", "Manchester", "Bristol", "Edinburgh"]),
]

SEGMENTS: list[str] = ["Consumer", "Corporate", "Enterprise", "Small Business"]

FIRST_NAMES = ["Aria", "Liam", "Nora", "Mateo", "Sora", "Elena", "Darius", "Maya", "Hugo", "Zoe"]
LAST_NAMES = ["Vance", "chen", "Lindqvist", "Kowalski", "Morales", "Patel", "Okafor", "Bakker"]

PRODUCTS: list[tuple[str, str, str, str, str]] = [
    ("SKU-1001", "Aurora Espresso Machine", "Home & Kitchen", "Coffee", "349.00"),
    ("SKU-1002", "Nordic Pour-Over Kettle", "Home & Kitchen", "Coffee", "79.50"),
    ("SKU-1003", "Velvet Roast Beans 1kg", "Grocery", "Beverages", "24.00"),
    ("SKU-1004", "Summit Mechanical Keyboard", "Electronics", "Peripherals", "159.00"),
    ("SKU-1005", "Meridian 4K USB-C Dock", "Electronics", "Accessories", "219.00"),
    ("SKU-1006", "Nimbus Noise-Canceling Headphones", "Electronics", "Audio", "289.00"),
    ("SKU-1007", "Strata Ergonomic Desk Chair", "Office", "Furniture", "499.00"),
    ("SKU-1008", "Boreal Aluminum Laptop Stand", "Office", "Accessories", "54.00"),
    ("SKU-1009", "Cascade Insulated Flask 1L", "Outdoors", "Hydration", "36.00"),
    ("SKU-1010", "Alpine Merino Travel Blanket", "Outdoors", "Gear", "88.00"),
    ("SKU-1011", "Solstice Smart LED Desk Lamp", "Office", "Lighting", "69.00"),
    ("SKU-1012", "Artisan Olive Oil Reserve 750ml", "Grocery", "Pantry", "29.50"),
]

CHANNELS = ["Web", "Mobile", "Partner", "Direct"]
PAYMENTS = ["Card", "Invoice", "Wire", "Wallet"]


def now_utc() -> datetime:
    return datetime.now(timezone.utc).replace(tzinfo=None, microsecond=0)


def make_product(product_id: int, spec: tuple[str, str, str, str, str], ts: datetime) -> tuple:
    sku, name, cat, sub_cat, price = spec
    return (product_id, sku, name, cat, sub_cat, Decimal(price), True, ts)


def make_customer(customer_id: int, created_at: datetime) -> tuple:
    first = random.choice(FIRST_NAMES).capitalize()
    last = random.choice(LAST_NAMES).capitalize()
    country, cities = random.choice(LOCATIONS)
    city = random.choice(cities)
    segment = random.choice(SEGMENTS)
    email = f"{first.lower()}.{last.lower()}.{customer_id}@example.org"
    return (customer_id, first, last, email, country, city, segment, created_at, True, created_at)


def make_order(
    order_id: int,
    order_ts: datetime,
    customers: list[tuple[int, str]],
    products: list[tuple[int, float]],
    status: str | None = None,
) -> list[tuple]:
    cust_id, ship_country = random.choice(customers)
    order_status = status or random.choice(["Pending", "Shipped", "Delivered"])
    channel = random.choice(CHANNELS)
    payment = random.choice(PAYMENTS)
    n_lines = random.randint(1, 3)
    picked = random.sample(products, k=min(n_lines, len(products)))
    rows = []
    for line_no, (prod_id, price) in enumerate(picked, 1):
        qty = random.randint(1, 5)
        disc = Decimal(random.choice(["0.00", "0.05", "0.10", "0.15"]))
        unit = Decimal(f"{price:.2f}")
        total = (unit * qty * (Decimal("1.00") - disc)).quantize(Decimal("0.01"))
        rows.append(
            (
                order_id,
                line_no,
                order_ts,
                cust_id,
                prod_id,
                qty,
                unit,
                disc,
                total,
                order_status,
                channel,
                payment,
                ship_country,
                order_ts,
            )
        )
    return rows
