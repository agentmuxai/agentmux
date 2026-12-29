// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pretend jobs a demo agent can be caught doing, all invented, all on the acme shop. Every step of one answer
 * reads from the same job, so the files, the change, the test and the mistake agree with each other.
 */
export type Scenario = {
    /** "dark mode": what the job is called in a sentence. */
    job: string;
    /** Its branch, its test filter and its test file are named after this. */
    slug: string;
    /** A message that says this is asking for this job. */
    asks: RegExp;
    /** Searched for; it is in `before`. */
    search: string;
    /** The file the job changes, and the change. */
    src: string;
    before: string;
    after: string;
    /** A second file, and the fix it needs after a failing test. */
    helper: string;
    helperBefore: string;
    helperAfter: string;
    /** How many tests the suite holds. */
    tests: number;
    /** Why the first run fails, said plainly. */
    trip: string;
    /** What the agent noticed. */
    note: string;
    /** "Dark mode is in". */
    done: string;
    /** A follow-up worth a card. */
    next: string;
    /** A writing job: it writes a page and has no failing test. */
    docs?: boolean;
};

export const CODE_JOBS: readonly Scenario[] = [
    {
        job: "discount codes", slug: "discounts", asks: /\b(?:discount|coupon|promo)/i, search: "subtotal", tests: 12,
        src: "src/cart/total.ts", before: "return subtotal + tax;", after: "return subtotal - discountFor(code, subtotal) + tax;",
        helper: "src/cart/discounts.ts", helperBefore: "return subtotal * rate;", helperAfter: "return Math.min(subtotal, subtotal * rate);",
        trip: "A 110% code paid the shopper to shop.", note: "The total is worked out in one place, so the code only has to go there.",
        done: "Discount codes are in", next: "Show the discount on the receipt",
    },
    {
        job: "dark mode", slug: "theme", asks: /\b(?:dark|theme|colou?r scheme)/i, search: "--page-bg", tests: 7,
        src: "src/theme.css", before: "body { background: var(--page-bg); }", after: "body { background: var(--page-bg); color-scheme: light dark; }",
        helper: "src/useTheme.ts", helperBefore: "return stored ?? \"light\";", helperAfter: "return stored ?? systemTheme();",
        trip: "The toggle forgot which way it was.", note: "Two colours are written by hand in the header; both become variables.",
        done: "Dark mode is in", next: "Check dark mode on the checkout pages",
    },
    {
        job: "the search box", slug: "search", asks: /\b(?:search)/i, search: "products.filter", tests: 9,
        src: "src/search/SearchBox.tsx", before: "return products.filter((p) => p.name === query);", after: "return products.filter((p) => matches(p, query));",
        helper: "src/search/matches.ts", helperBefore: "return product.name.includes(query);", helperAfter: "return fold(product.name).includes(fold(query));",
        trip: "Searching for \"Mug\" did not find the mug.", note: "Search only matched exact names, which nobody types.",
        done: "Search finds things now", next: "Add search suggestions",
    },
    {
        job: "a CSV export of orders", slug: "export", asks: /\b(?:csv|export|spreadsheet)/i, search: "toRows", tests: 8,
        src: "src/reports/orders.ts", before: "return toRows(orders);", after: "return toCsv(toRows(orders));",
        helper: "src/reports/toCsv.ts", helperBefore: "return row.join(\",\");", helperAfter: "return row.map(quote).join(\",\");",
        trip: "A name with a comma became two customers.", note: "The rows already exist; the export only has to write them safely.",
        done: "Orders export to CSV", next: "Let the export pick a date range",
    },
    {
        job: "a sign-in rate limit", slug: "rate-limit", asks: /\b(?:rate.?limit|sign.?in|log.?in)/i, search: "attempts", tests: 6,
        src: "src/auth/signIn.ts", before: "attempts += 1;", after: "attempts += 1;\nif (attempts > LIMIT) return tooMany(retryIn(since));",
        helper: "src/auth/retryIn.ts", helperBefore: "return WINDOW - since;", helperAfter: "return Math.max(0, WINDOW - since);",
        trip: "It asked someone to wait minus four seconds.", note: "Tries were counted and then ignored.",
        done: "Sign-in slows down after five tries", next: "Tell the shopper how long to wait",
    },
    {
        job: "the date bug on invoices", slug: "dates", asks: /\b(?:dates?\b|time.?zone|invoice)/i, search: "toISOString", tests: 11,
        src: "src/invoice/date.ts", before: "return at.toISOString().slice(0, 10);", after: "return formatDay(at, shop.timeZone);",
        helper: "src/invoice/formatDay.ts", helperBefore: "return at.toLocaleDateString(\"en-CA\");", helperAfter: "return at.toLocaleDateString(\"en-CA\", { timeZone });",
        trip: "It was still tomorrow in one time zone.", note: "Invoices used the server's day, not the shop's.",
        done: "Invoices show the right day", next: "Add the time zone to the invoice footer",
    },
    {
        job: "lazy loading for product images", slug: "images", asks: /\b(?:image|picture|photo|lazy)/i, search: "<img src", tests: 5,
        src: "src/catalog/ProductCard.tsx", before: "<img src={product.image} />", after: "<img src={product.image} loading=\"lazy\" width={320} height={320} />",
        helper: "src/catalog/imageSize.ts", helperBefore: "return { width: 0, height: 0 };", helperAfter: "return { width: 320, height: 320 };",
        trip: "The page jumped as each picture arrived.", note: "All sixty pictures loaded before the first one showed.",
        done: "Pictures load as you scroll", next: "Serve smaller pictures to phones",
    },
    {
        job: "saved carts", slug: "saved-carts", asks: /\b(?:saved? carts?|wish.?list)/i, search: "cart.clear", tests: 10,
        src: "src/cart/session.ts", before: "cart.clear();", after: "saveCart(shopper.id, cart);\ncart.clear();",
        helper: "src/cart/saveCart.ts", helperBefore: "store.set(id, cart);", helperAfter: "store.set(id, cart.snapshot());",
        trip: "Every saved cart was empty, very efficiently.", note: "Signing out threw the cart away.",
        done: "Carts survive signing out", next: "Email a reminder about a saved cart",
    },
    {
        job: "gift cards", slug: "gift-cards", asks: /\b(?:gift)/i, search: "amountDue", tests: 14,
        src: "src/checkout/pay.ts", before: "charge(card, amountDue);", after: "charge(card, amountDue - useGiftCard(code, amountDue));",
        helper: "src/checkout/useGiftCard.ts", helperBefore: "return card.balance;", helperAfter: "return Math.min(card.balance, due);",
        trip: "A large gift card bought a mug and owed change.", note: "The gift card has to come off before the card is charged.",
        done: "Gift cards work at checkout", next: "Show what is left on a gift card",
    },
    {
        job: "a stock counter", slug: "stock", asks: /\b(?:stock|inventory)/i, search: "stock -=", tests: 8,
        src: "src/orders/place.ts", before: "stock -= 1;", after: "stock = reserve(stock, line.quantity);",
        helper: "src/orders/reserve.ts", helperBefore: "return stock - quantity;", helperAfter: "if (quantity > stock) throw new SoldOut();\nreturn stock - quantity;",
        trip: "The shop sold minus two teapots.", note: "An order for three took one from the shelf.",
        done: "Stock counts what was ordered", next: "Warn when stock is low",
    },
    {
        job: "shipping estimates", slug: "shipping", asks: /\b(?:shipping|postage)/i, search: "flatRate", tests: 9,
        src: "src/checkout/shipping.ts", before: "return flatRate;", after: "return rateFor(address.country, weight);",
        helper: "src/checkout/rates.ts", helperBefore: "return RATES[country];", helperAfter: "return RATES[country] ?? RATES.other;",
        trip: "Shipping to a new country cost nothing at all.", note: "Everyone paid the same, wherever they lived.",
        done: "Shipping is estimated by country", next: "Offer a pickup option",
    },
    {
        job: "form errors that say something", slug: "forms", asks: /\b(?:forms?\b|validation|error messages?)/i, search: "Invalid input", tests: 6,
        src: "src/checkout/AddressForm.tsx", before: "setError(\"Invalid input\");", after: "setError(describe(field, value));",
        helper: "src/checkout/describe.ts", helperBefore: "return `Check ${field}.`;", helperAfter: "return value ? `Check ${field}.` : `Add your ${field}.`;",
        trip: "It asked people to check a box they had not seen.", note: "Every mistake got the same two words.",
        done: "Form errors say what to fix", next: "Save the address for next time",
    },
    {
        job: "an order history page", slug: "history", asks: /\b(?:order history|past orders)/i, search: "orders[0]", tests: 7,
        src: "src/account/Orders.tsx", before: "return <Order order={orders[0]} />;", after: "return <For each={newestFirst(orders)}>{(o) => <Order order={o} />}</For>;",
        helper: "src/account/newestFirst.ts", helperBefore: "return orders.sort(byDate);", helperAfter: "return [...orders].sort(byDate).reverse();",
        trip: "The newest order was hiding at the bottom.", note: "Only one order was ever shown.",
        done: "Past orders are all listed", next: "Add a reorder button",
    },
    {
        job: "keyboard support for the menu", slug: "menu", asks: /\b(?:menu|keyboard|accessib|a11y)/i, search: "onClick={open}", tests: 10,
        src: "src/nav/Menu.tsx", before: "<div onClick={open}>Shop</div>", after: "<button onClick={open} onKeyDown={onMenuKey}>Shop</button>",
        helper: "src/nav/onMenuKey.ts", helperBefore: "if (e.key === \"Enter\") open();", helperAfter: "if (e.key === \"Enter\" || e.key === \" \") open();\nif (e.key === \"Escape\") close();",
        trip: "The menu opened and would not leave.", note: "The menu could only be used with a mouse.",
        done: "The menu works from the keyboard", next: "Check the focus ring on every button",
    },
    {
        job: "caching for the catalog", slug: "cache", asks: /\b(?:cach|faster|slow|speed|performance)/i, search: "loadCatalog", tests: 8,
        src: "src/catalog/load.ts", before: "return loadCatalog();", after: "return cached(\"catalog\", loadCatalog, MINUTE);",
        helper: "src/catalog/cached.ts", helperBefore: "if (hit) return hit.value;", helperAfter: "if (hit && now() < hit.until) return hit.value;",
        trip: "Yesterday's prices were very loyal.", note: "The catalog was read again for every visitor.",
        done: "The catalog is cached for a minute", next: "Clear the cache when a price changes",
    },
    {
        job: "currency formatting", slug: "money", asks: /\b(?:currenc|price|money|dollar)/i, search: "toFixed(2)", tests: 13,
        src: "src/money/format.ts", before: "return \"$\" + amount.toFixed(2);", after: "return money.format(amount);",
        helper: "src/money/money.ts", helperBefore: "new Intl.NumberFormat(\"en-US\");", helperAfter: "new Intl.NumberFormat(\"en-US\", { style: \"currency\", currency: \"USD\" });",
        trip: "Prices lost their dollar sign and some self-respect.", note: "Money was glued together from strings.",
        done: "Prices are formatted properly", next: "Support a second currency",
    },
    {
        job: "a retry for failed payments", slug: "retry", asks: /\b(?:retry|failed payment|payment fail)/i, search: "await charge", tests: 9,
        src: "src/payments/collect.ts", before: "await charge(order);", after: "await retry(() => charge(order), { times: 3, key: order.id });",
        helper: "src/payments/retry.ts", helperBefore: "for (let i = 0; i <= times; i++)", helperAfter: "for (let i = 0; i < times; i++)",
        trip: "It tried four times when told three.", note: "One slow answer from the provider lost the sale.",
        done: "A failed payment is tried again", next: "Tell the shopper when a payment is retried",
    },
    {
        job: "a welcome email", slug: "welcome", asks: /\b(?:welcome|e-?mail|sign.?up)/i, search: "createAccount", tests: 5,
        src: "src/account/signUp.ts", before: "await createAccount(form);", after: "const account = await createAccount(form);\nqueueWelcome(account);",
        helper: "src/mail/queueWelcome.ts", helperBefore: "send(template, account.email);", helperAfter: "send(template, account.email, { name: account.name });",
        trip: "The email began \"Hello {name}\".", note: "New shoppers heard nothing after signing up.",
        done: "New shoppers get a welcome", next: "Add an unsubscribe link",
    },
    {
        job: "a not-found page", slug: "not-found", asks: /\b(?:404|not.?found)/i, search: "return null", tests: 4,
        src: "src/routes.tsx", before: "return null;", after: "return <NotFound path={location.pathname} />;",
        helper: "src/pages/NotFound.tsx", helperBefore: "<a href=\"home\">Back to the shop</a>", helperAfter: "<a href=\"/\">Back to the shop</a>",
        trip: "The way home led to another not-found page.", note: "A wrong address showed a blank screen.",
        done: "Wrong addresses get a real page", next: "Suggest products on the not-found page",
    },
    {
        job: "quantity buttons", slug: "quantity", asks: /\b(?:quantit)/i, search: "quantity + 1", tests: 11,
        src: "src/cart/Line.tsx", before: "setQuantity(quantity + 1);", after: "setQuantity(clamp(quantity + step, 0, 99));",
        helper: "src/cart/clamp.ts", helperBefore: "return Math.min(low, Math.max(value, high));", helperAfter: "return Math.max(low, Math.min(value, high));",
        trip: "The minimum and the maximum had swapped jobs.", note: "You could add a mug but never take one away.",
        done: "Quantities go up and down", next: "Remember the quantity after a reload",
    },
];

export const DOC_JOBS: readonly Scenario[] = [
    {
        job: "the README's setup steps", slug: "readme", asks: /\b(?:readme|set.?up)/i, search: "npm start", tests: 3, docs: true,
        src: "README.md", before: "Run `npm start`.", after: "Run `npm install`, then `npm start`.",
        helper: "docs/setup.md", helperBefore: "Node is required.", helperAfter: "Node 22 or newer is required.",
        trip: "", note: "The first step was missing, and it is the one everyone needs.",
        done: "The setup steps are complete", next: "Add a troubleshooting section",
    },
    {
        job: "the refunds page for support", slug: "refunds", asks: /\b(?:refund)/i, search: "Refunds", tests: 3, docs: true,
        src: "docs/refunds.md", before: "## Refunds", after: "## Refunds\nRefunds go back to the card that paid, within five days.",
        helper: "docs/index.md", helperBefore: "- Orders", helperAfter: "- Orders\n- Refunds",
        trip: "", note: "Support was answering the same question by hand.",
        done: "Refunds are written down", next: "Link the refunds page from checkout",
    },
    {
        job: "the API notes for /cart/total", slug: "api-notes", asks: /\b(?:\bapi\b|endpoint)/i, search: "/cart/total", tests: 3, docs: true,
        src: "docs/api.md", before: "GET /cart/total", after: "GET /cart/total returns subtotal, tax and total, in cents.",
        helper: "README.md", helperBefore: "## API", helperAfter: "## API\nSee docs/api.md.",
        trip: "", note: "The endpoint existed, and only its author knew what came back.",
        done: "The endpoint is documented", next: "Add an example response",
    },
    {
        job: "the release notes", slug: "release-notes", asks: /\b(?:release notes|changelog)/i, search: "Unreleased", tests: 3, docs: true,
        src: "CHANGELOG.md", before: "## Unreleased", after: "## Unreleased\n- The cart total is shown in the header.",
        helper: "docs/releasing.md", helperBefore: "Tag the release.", helperAfter: "Update CHANGELOG.md, then tag the release.",
        trip: "", note: "Three changes had shipped with nothing written about them.",
        done: "The release notes are up to date", next: "Draft the announcement",
    },
];
