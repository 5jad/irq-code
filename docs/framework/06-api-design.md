# 06 · تصميم الواجهة البرمجية (API Design)

> **الحالة:** مقترح · **يعتمد على:** [05](05-project-layout.md) · **التالي:** [07 الأمان](07-security.md)
> **تنبيه:** كل كود IRQ هنا **صياغة مقترحة**، ويعتمد على إضافات [03](03-language-prerequisites.md). لا يترجم اليوم.

## الخلاصة

- **الـroute دالة عادية.** معاملاتها تحدد مدخلاتها، ونوع الإرجاع يحدد الرد، وأخطاؤها تحدد الحالات الأخرى.
- **ثلاثة structs بأسماء ثابتة** للمدخلات: `Path` و`Query` و`Payload`. الإطار يملؤها ويتحقق منها قبل استدعاء الدالة.
- **الأخطاء تُترجم إلى HTTP بجانب الميزة** (`app/<ميزة>/errors.irq`)، والمشتركة في `app/errors.irq`.
- **SQL نص حرفي + معاملات.** حقن SQL لا يترجم.
- **لا middleware بالمعنى التقليدي.** الحماية (auth) قسم معلن في توقيع الـroute.

---

## 1. مثال كامل: من الـURL إلى قاعدة البيانات

الطلب: `POST /orders` بجسم `{"product": 7, "quantity": 2}`. الميزة `orders` تستخدم ميزة `products`، والجداول مملوكة ([05 §5](05-project-layout.md)): `orders` لا تلمس جدول `products`، بل تستدعي دالة عامة منه.

### `app/orders/model.irq`: الأنواع والقواعد النقية

```irq
pub struct OrderId
  value: i64

pub struct Quantity
  value: u32

pub enum Status
  Pending
  Paid
  Cancelled

pub struct Order
  id: OrderId
  user: UserId
  product: products.ProductId
  quantity: Quantity
  status: Status

pub fn quantity(n: u32) -> Quantity | err(InvalidQuantity)
  body:
    if n == 0 or n > 100:
      return err(InvalidQuantity)
    return ok(Quantity(value: n))
```

### `app/orders/service.irq`: العملية

```irq
use products

pub fn place_order(db: Db, user: UserId, product: products.ProductId, q: Quantity) -> Order | err(NotFound, OutOfStock)
  reads: db
  writes: db
  ensures: result.quantity == q
  body:
    try products.reserve_stock(db, product, q.value)
    let id: i64 = try insert(db, "INSERT INTO orders (user_id, product_id, quantity, status) VALUES (?, ?, ?, 'Pending')", [user.value, product.value, q.value])
    return ok(Order(id: OrderId(value: id), user: user, product: product, quantity: q, status: Pending))
```

### `app/orders/routes/index.irq`: الحد

```irq
pub struct Payload
  product: products.ProductId
  quantity: u32

pub fn post(payload: Payload, user: CurrentUser, db: Db) -> Order | err(InvalidQuantity, NotFound, OutOfStock)
  auth: user
  reads: db
  writes: db
  body:
    let q: Quantity = try quantity(payload.quantity)
    return ok(try place_order(db, user.id, payload.product, q))
```

### `app/orders/errors.irq`: أخطاء الميزة

```irq
pub fn status(error: Error) -> u32
  body:
    match error:
      InvalidQuantity:
        return 400
      OutOfStock:
        return 409
```

(`NotFound` → 404 في `app/errors.irq` المشترك.)

### ما يحدث

| الخطوة | من يقوم بها | النتيجة |
| --- | --- | --- |
| `POST /orders` ← `app/orders/routes/index.irq` → `fn post` | الإطار (جدول مولّد) | |
| JSON ← `Payload`، و`7` ← `ProductId` | الإطار | حقل ناقص أو نوع خاطئ → `400` مع اسم الحقل |
| `auth: user` ← `CurrentUser` | الإطار | غير مسجل → `401` |
| `quantity(...)` ← `Quantity` | الـroute (الحد) | `0` أو `> 100` → `err(InvalidQuantity)` → `400` |
| `products.reserve_stock` | ميزة `products` (مالكة جدولها) | `err(OutOfStock)` → `409` |
| `place_order` | ميزة `orders` | `ok(Order)` → `200` + JSON |

**لاحظ:**
- الـroute يفحص المدخلات مرة واحدة، ثم يستدعي الـservice.
- الـservice يرتب العمليات، و`model` يحمل الأنواع والقواعد.
- جدول `products` يُعدّل من ميزته فقط.
- **تمرير `user` مكان `product` لا يترجم**، لأنهما `UserId` و`ProductId`.

## 2. توقيع الـroute

```text
pub fn <method>(<مدخلات>, <هوية>, <قدرات>) -> <نوع الرد> | err(<أخطاء>)
  auth: none | user | role(<اسم>)      ← إلزامي لكل route (لا افتراضي)
  reads: ... / writes: ... / net        ← الآثار، كما في اللغة
  body:
```

### المعاملات المسموحة، بترتيب ثابت

| الترتيب | المعامل | النوع | المصدر | الفشل |
| --- | --- | --- | --- | --- |
| 1 | `path` | `Path` | أجزاء `[name]` في المسار | `404` إذا لم يطابق النوع |
| 2 | `query` | `Query` | `?a=1&b=2` | `400` |
| 3 | `payload` | `Payload` | جسم JSON (أو form) | `400` / `413` / `415` |
| 4 | `user` | `CurrentUser` | الجلسة أو token، فقط مع `auth: user` أو `role(...)` | `401` / `403` |
| 5 | `headers` | `Headers` | headers الطلب (قراءة فقط) | — |
| 6+ | قدرات | `Db`، `Clock`، `Http`، `Log`، `Secrets`، `Dir` | الـruntime | — |

- **الاسم والنوع معاً ثابتان:** `payload: Payload` فقط (`body` كلمة محجوزة: قسم `body:`). هذا يجعل التوقيع يُقرأ كجدول.
- **أي معامل آخر = خطأ** مع رسالة تشرح المسموح.
- `GET` و`DELETE` لا يأخذان `payload`.

### `auth` إلزامي

كل route **يجب** أن يعلن `auth:`، حتى العام منه (`auth: none`). هكذا لا يوجد endpoint "نسي" الحماية: النسيان خطأ ترجمة.

## 3. أنواع الرد

| يُرجع الـroute | الرد |
| --- | --- |
| struct أو enum أو list | `200` + JSON (من `encode_json`) |
| `Created(value)` | `201` + JSON + `Location` |
| `NoContent` | `204` |
| `Redirect(to: "/path")` | `303` |
| `Html` | `200` + HTML (انظر §7) |
| `Response` | تحكم كامل: الحالة والـheaders والجسم. للحالات النادرة فقط |

الاختيار الافتراضي (struct ← JSON) يغطي أغلب الـAPIs بدون أي كتابة إضافية.

## 4. الأخطاء

كل ميزة لها `errors.irq` يحدد حالة HTTP **لأخطائها**، و`app/errors.irq` للأخطاء المشتركة ([05 §9](05-project-layout.md)).

- `Error` enum يولّده الإطار تلقائياً من كل أسماء الأخطاء التي تظهر في توقيعات الـroutes، و`errors.irq` يعمل `match` عليه.

- `match` شامل (من `enum`): خطأ جديد في أي route بدون حالة في ميزته أو في الملف المشترك = **خطأ ترجمة**، وكذلك خطأ له حالتان في ملفين.
- شكل جسم الخطأ موحد لكل التطبيق:

```json
{"error": "OutOfStock", "trace_id": "01JD8..."}
```

- أخطاء التحقق من المدخلات تضيف تفاصيل الحقل:

```json
{"error": "InvalidData", "field": "$.quantity", "reason": "expected u32, found -3", "trace_id": "01JD8..."}
```

## 5. قاعدة البيانات

### الاستعلامات

| الدالة | الإرجاع | الفشل |
| --- | --- | --- |
| `query(db, sql, params)` | `list<T>` (T من السياق) | `DbError` |
| `query_one(db, sql, params)` | `T` | `NotFound`، `DbError` |
| `query_opt(db, sql, params)` | `opt<T>` | `DbError` |
| `execute(db, sql, params)` | عدد الصفوف `u64` | `DbError` |
| `insert(db, sql, params)` | المعرّف `i64` | `DbError` |
| `transaction(db, ...)` | انظر أسفل | |

### القواعد

1. **`sql` نص حرفي ثابت.** `query(db, "SELECT ... WHERE id = " + to_str(id), [])` **لا يترجم**. الرسالة: "SQL must be a string literal; pass values as parameters (`?`)". **حقن SQL مستحيل بالبناء.**
2. **عدد `?` = عدد المعاملات**، يُفحص وقت الترجمة.
3. **أعمدة النتيجة = حقول struct النتيجة بالاسم.** `irq web check` يقارنها مع مخطط قاعدة البيانات (من الـmigrations)، فخطأ اسم عمود يظهر قبل التشغيل.
4. **ملكية الجداول:** SQL ميزة يذكر جداولها فقط، وجداول غيرها عبر دوالها العامة ([05 §5](05-project-layout.md)).
5. **المعاملات (transactions):** كل طلب يغيّر البيانات (`writes: db`) يُنفذ داخل transaction واحدة تلقائياً. نجاح ← commit، و`err` أو trap ← rollback. لا "نصف عملية" محفوظة. ⚖️ **الثمن:** لا تحكم يدوي في البداية.

### الـmigrations

ملفات SQL مرقمة في `db/migrations/`. الأمر `irq web db migrate` ينفذها بالترتيب ويسجل ما نُفذ. لا migrations بالكود (أوضح وأسهل للمراجعة).

## 6. الهوية والصلاحيات (Auth)

| `auth:` | المعنى | المعامل المتاح |
| --- | --- | --- |
| `none` | عام | — |
| `user` | أي مستخدم مسجل | `user: CurrentUser` |
| `role(admin)` | مستخدم بدور معين | `user: CurrentUser` |

- كيفية التحقق (جلسات، أو JWT، أو مزود خارجي) تُحدد مرة واحدة في `irq.toml` → `[auth]`.
- `CurrentUser` struct ثابت (`id`، و`roles`) يملؤه الإطار. لا يمكن إنشاؤه يدوياً في الـroute (مثل `Dir` اليوم)، فلا يمكن تزوير الهوية.

## 7. HTML · **منفذ** (W6، [`../web.md`](../web.md#pages-html))

الإصدار الأول **API فقط**. عند إضافة HTML:

- قوالب كدوال IRQ تبني `Html` عبر دوال (`div`، `p`، `text`...)، وليس نصوصاً.
- `text(s)` يعمل escape تلقائياً **دائماً**. لا يوجد "raw HTML" إلا عبر `trusted_html(...)` الذي تظهره `irq web check` في قائمة مراجعة أمنية.
- النتيجة: **XSS مستحيل** إلا بقرار صريح ظاهر.

## 8. ما بدل الـmiddleware؟

في أطر أخرى، الـmiddleware كود يعمل قبل/بعد كل route، ويُسجل في مكان بعيد عن الـroute. هذا مصدر غموض كبير ("ليش هذا الطلب رجع 401؟"). البديل هنا:

| حاجة الـmiddleware المعتادة | البديل في irq-web |
| --- | --- |
| تسجيل الدخول | `auth:` في توقيع كل route |
| السجلات (logging) | تلقائي في الـruntime، سطر JSON لكل طلب |
| CORS، حدود الحجم، المهلة | `irq.toml` → `[web]` |
| ضغط الردود، headers الأمان | تلقائي في الـruntime |
| تحديد المعدل (rate limit) | `irq.toml` → `[limits]`، ويمكن تخصيصه لكل route |
| منطق مشترك بين routes | دالة عامة في `service.irq` لميزة، أو دالة نقية في `shared/`، تستدعى صراحة |

**المبدأ:** كل ما يؤثر على الـroute **إما في توقيعه، أو في `irq.toml`**. لا مكان ثالث.

## القرارات

| القرار | السبب | البديل المرفوض |
| --- | --- | --- |
| ✅ `Path`/`Query`/`Payload` بأسماء ثابتة | التوقيع يُقرأ كجدول، وAI لا يخترع أسماء | extractors حرة الأسماء كما في Axum |
| ✅ `auth:` إلزامي | لا endpoint ينسى الحماية | حماية افتراضية تُنسى أو تُعطل بصمت |
| ✅ SQL حرفي | حقن مستحيل، وSQL مألوف | ORM: استعلامات مخفية ومشاكل N+1 |
| ✅ transaction تلقائية لكل طلب كتابة | لا بيانات نصف محفوظة | تحكم يدوي: سهل النسيان |
| ✅ لا middleware | كل شيء في التوقيع أو `irq.toml` | سلاسل middleware: سلوك بعيد عن الكود |
| ⚖️ API فقط أولاً | **الثمن:** لا صفحات HTML في الإصدار الأول | HTML من البداية: نطاق أكبر |

## أسئلة مفتوحة

- ❓ طريقة الـauth الأولى: جلسات بكوكيز، أم JWT؟ الاقتراح: جلسات (أبسط وأأمن افتراضياً).
- ❓ هل ملفات `errors.irq` تسمح بحالة افتراضية لكل الأخطاء غير المذكورة؟ الاقتراح: لا (شامل إلزامياً).
