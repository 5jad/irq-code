# 05 · هيكل المشروع: الملفات والمجلدات والأسماء

> **الحالة:** مقترح · **يعتمد على:** [04](04-architecture.md) · **التالي:** [06 تصميم الواجهة البرمجية](06-api-design.md)

## الخلاصة

- **كل شيء له مكان واحد معروف مسبقاً.** من الـURL تعرف الملف، ومن الملف تعرف الـURL.
- **ستة مجلدات فقط**، ولكل مجلد سؤال واحد يجيب عنه.
- **الطبقات مفروضة بالأداة:** `routes ← services ← models`. الاستيراد بالاتجاه المعاكس خطأ ترجمة.
- **الأسماء لها قواعد ثابتة** (جدول §5). الأداة ترفض المخالف وتقترح الاسم الصحيح.
- **الأداة تطبع الخريطة:** `irq web map` يعطي AI والمبرمج البنية كاملة بدون فتح أي ملف.

---

## 1. شكل المشروع

```text
shop/                              ← جذر المشروع
├── irq.toml                       ← الإعدادات (ملف واحد، 04 §7)
│
├── app/                           ← كل كود IRQ هنا فقط
│   ├── routes/                    ← "ماذا يستقبل الخادم؟"     URL = مسار الملف
│   │   ├── index.irq              ←   /
│   │   ├── health.irq             ←   /health
│   │   ├── products/
│   │   │   ├── index.irq          ←   /products
│   │   │   └── [id].irq           ←   /products/:id
│   │   └── orders/
│   │       ├── index.irq          ←   /orders
│   │       └── [id]/
│   │           ├── index.irq      ←   /orders/:id
│   │           └── cancel.irq     ←   /orders/:id/cancel
│   │
│   ├── services/                  ← "ماذا يفعل النظام؟"       منطق الأعمال
│   │   ├── products.irq
│   │   └── orders.irq
│   │
│   ├── models/                    ← "ما شكل البيانات؟"        structs و enums فقط
│   │   ├── product.irq
│   │   └── order.irq
│   │
│   └── errors.irq                 ← "أي خطأ = أي HTTP status؟" (ملف واحد)
│
├── db/                            ← "ما شكل قاعدة البيانات؟"
│   └── migrations/
│       ├── 0001_create_products.sql
│       └── 0002_create_orders.sql
│
├── tests/                         ← "هل يعمل؟"
│   ├── products.test.irq          ←   اختبارات IRQ (منطق الخدمات)
│   └── http/
│       └── orders.http.toml       ←   حالات طلب ← رد متوقع (بيانات، مو كود)
│
├── public/                        ← ملفات ثابتة تُخدم كما هي (صور، CSS)
│
└── .irq/                          ← مولّد آلياً. لا يُعدّل يدوياً، ولا يُرفع لـgit
    ├── routes.json
    ├── map.json
    └── openapi.json
```

### المجلدات الستة

| المجلد | السؤال | يحتوي | لا يحتوي أبداً |
| --- | --- | --- | --- |
| `app/routes/` | ماذا يستقبل الخادم؟ | دالة لكل HTTP method، واستخراج المدخلات، وتحويل النتيجة لرد | منطق أعمال، أو SQL، أو حسابات |
| `app/services/` | ماذا يفعل النظام؟ | قواعد الأعمال، والاستعلامات، والعقود | أي شيء عن HTTP (`Request`، والحالات) |
| `app/models/` | ما شكل البيانات؟ | `struct` و`enum` ودوال نقية صغيرة عليها | قدرات (`Db`، `Clock`)، أو آثار |
| `db/` | ما شكل قاعدة البيانات؟ | ملفات SQL مرقمة للـmigrations | بيانات حقيقية أو أسرار |
| `tests/` | هل يعمل؟ | اختبارات IRQ، وحالات HTTP كبيانات | كود إنتاج |
| `public/` | ماذا يُخدم كما هو؟ | صور، وCSS، وخطوط | كود |

## 2. قاعدة التوجيه: الملف = الـURL

| مسار الملف | الـURL | ملاحظة |
| --- | --- | --- |
| `routes/index.irq` | `/` | `index` يعني جذر المجلد |
| `routes/health.irq` | `/health` | |
| `routes/products/index.irq` | `/products` | |
| `routes/products/[id].irq` | `/products/:id` | `[name]` = جزء متغير، يُستخرج إلى `Path.id` |
| `routes/orders/[id]/cancel.irq` | `/orders/:id/cancel` | يمكن تداخل الأجزاء المتغيرة |

**داخل ملف الـroute:** اسم الدالة هو الـHTTP method. لا شيء آخر مسموح كدالة عامة:

| الدالة | الـmethod |
| --- | --- |
| `pub fn get(...)` | GET |
| `pub fn post(...)` | POST |
| `pub fn put(...)` | PUT |
| `pub fn patch(...)` | PATCH |
| `pub fn delete(...)` | DELETE |

- دوال مساعدة داخل الملف مسموحة **بدون** `pub`.
- ملف route بدون أي دالة method = خطأ.
- `pub fn` باسم آخر = خطأ مع اقتراح: "هل تقصد `post`؟".

**النتيجة:** للعثور على كود `DELETE /orders/7`، افتح `routes/orders/[id]/index.irq` وابحث عن `fn delete`. لا بحث، ولا تخمين.

## 3. اتجاه الاعتماد (Layering)

```text
   routes  ──────▶  services  ──────▶  models
     │                                   ▲
     └───────────────────────────────────┘   (routes تستخدم models للأنواع مباشرة)

   errors.irq  ◀── الكل يقرأ أسماء الأخطاء
```

| من ⬇ يستورد ➡ | `models` | `services` | `routes` |
| --- | --- | --- | --- |
| `routes` | ✅ | ✅ | ❌ |
| `services` | ✅ | ✅ (خدمة أخرى) | ❌ |
| `models` | ✅ (نموذج آخر) | ❌ | ❌ |

- المخالفة **خطأ ترجمة** من `irq web check`، برسالة تشرح الطبقة الصحيحة.
- لا دورات استيراد (مفروض في اللغة اليوم).
- `models` بلا قدرات وبلا آثار: نقية دائماً، فاختبارها لا يحتاج إعداد.

**لماذا هذا مهم لـAI؟** أكثر خطأ تنظيمي يرتكبه AI هو وضع المنطق في المكان الخاطئ (SQL داخل الـroute مثلاً). هنا هذا لا يترجم.

## 4. ما يحتويه كل نوع ملف: قوالب ثابتة

كل ملف يبدأ بنفس الترتيب، حتى تعرف وين تلقى أي شيء داخله.

**ملف route:**

```text
mod <اسم مشتق من المسار>         ← تولّده الأداة، مثلاً routes_products_id
use <services ...>
use <models ...>

pub struct Path                  ← فقط إذا في [param] بالمسار
pub struct Query                 ← فقط إذا يقرأ query string
pub struct Body                  ← فقط لـpost/put/patch

pub fn get(...)                  ← الدوال بترتيب ثابت: get, post, put, patch, delete
pub fn post(...)
fn helper(...)                   ← المساعدات الخاصة في الأخير
```

**ملف service:** الدوال العامة أولاً بترتيب أبجدي، ثم الخاصة. كل دالة عامة لها عقد (`requires`/`ensures`) عندما يمكن كتابته.

**ملف model:** `struct` و`enum` أولاً، ثم دوال نقية عليها.

`irq fmt` يرتّب أجزاء الملف بهذا الترتيب تلقائياً، فالترتيب ليس مسألة ذوق.

## 5. قواعد الأسماء

| الشيء | القاعدة | مثال صحيح | مثال مرفوض |
| --- | --- | --- | --- |
| مجلد/ملف route | حروف صغيرة و`-` للفصل (لأنه يظهر في الـURL) | `order-items.irq` | `OrderItems.irq` |
| جزء متغير | `[snake_case]` | `[order_id].irq` | `[orderId].irq` |
| ملف service / model | `snake_case`، و**مفرد** للـmodel وجمع للـservice | `models/order.irq`، `services/orders.irq` | `models/orders.irq` |
| struct / enum | `PascalCase` مفرد | `Order`، `OrderStatus` | `orders`، `Order_Status` |
| حالات enum | `PascalCase` | `Pending`، `Shipped` | `PENDING` |
| دالة / متغير / حقل | `snake_case` | `total_price` | `totalPrice` |
| خطأ | `PascalCase` يصف ما حدث | `OutOfStock` | `Error1`، `Bad` |
| دالة service | فعل + اسم | `create_order`، `find_product` | `order`، `doIt` |
| ملف اختبار | `<الهدف>.test.irq` | `orders.test.irq` | `test_orders.irq` |
| migration | `NNNN_وصف.sql` بأرقام متتالية | `0003_add_status.sql` | `new.sql` |

## 5.1 حدود الحجم

| الشيء | تنبيه عند | السبب |
| --- | --- | --- |
| ملف | > 300 سطر | ملف كبير = أكثر من مفهوم واحد |
| دالة | > 40 سطر | دالة كبيرة صعبة الفهم والإثبات |
| معاملات دالة | > 6 | استخدم struct |
| تداخل الكتل | > 4 مستويات | استخرج دالة |

تنبيهات وليست أخطاء، لكن `irq web check --strict` يجعلها أخطاء، والقوالب تستخدم `--strict`.

## 6. الخريطة: فهم المشروع بدون فتح ملفاته

`irq web map` يطبع بنية التطبيق كاملة كـJSON. هذا أول شيء يقرأه AI قبل أي تعديل:

```json
{
  "routes": [
    {"method": "GET",    "path": "/products/:id", "file": "app/routes/products/[id].irq",
     "input": {"path": "Path{id: i64}"}, "output": "ProductView",
     "errors": {"NotFound": 404}, "effects": ["reads: db"], "auth": "none"},
    {"method": "POST",   "path": "/orders", "file": "app/routes/orders/index.irq",
     "input": {"body": "Body{product_id: i64, quantity: u32}"}, "output": "OrderView",
     "errors": {"OutOfStock": 409, "NotFound": 404}, "effects": ["reads: db", "writes: db"], "auth": "user"}
  ],
  "services": [
    {"name": "orders.create_order", "file": "app/services/orders.irq",
     "signature": "fn create_order(db: Db, user_id: i64, product_id: i64, quantity: u32) -> Order | err(OutOfStock, NotFound)",
     "contracts": ["requires: quantity > 0"], "effects": ["reads: db", "writes: db"]}
  ],
  "models": ["Product", "Order", "OrderStatus"],
  "tables": ["products", "orders"]
}
```

ومنها `irq web map --markdown` يولّد صفحة مقروءة للإنسان بنفس المحتوى.

## 7. ما يدخل git وما لا يدخل

| يدخل git | لا يدخل git |
| --- | --- |
| `irq.toml`، `app/`، `db/`، `tests/`، `public/` | `.irq/` (يُولّد)، `target/`، ملفات `.env`، أي سر |

`irq web new` ينشئ `.gitignore` الصحيح.

## القرارات

| القرار | السبب | البديل المرفوض |
| --- | --- | --- |
| ✅ مسار الملف = URL | لا بحث، ولا تسجيل، ولا تعارض | جدول routes يدوي: يتباعد عن الكود |
| ✅ اسم الدالة = method | واضح ومحدود (5 أسماء) | decorators: سحر مخفي |
| ✅ 3 طبقات مفروضة | يمنع الفوضى التي يصنعها AI | طبقات اختيارية: لا تُحترم |
| ✅ قوالب ترتيب داخل الملف ويفرضها `irq fmt` | كل الملفات تُقرأ بنفس الطريقة | حرية الترتيب |
| ⚖️ حدود الحجم | **الثمن:** تقسيم ملفات أحياناً بشكل مصطنع | لا حدود: ملفات بآلاف الأسطر |

## أسئلة مفتوحة

- ❓ هل نسمح بمجلدات فرعية داخل `services/` و`models/` للمشاريع الكبيرة؟ الاقتراح: نعم بمستوى واحد فقط، مثل `services/billing/invoices.irq`.
