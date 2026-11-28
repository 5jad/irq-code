# 05 · هيكل المشروع: الميزات، والملفات، والأسماء

> **الحالة:** مقرر (2026-11-28) · **يعتمد على:** [04](04-architecture.md) · **التالي:** [06 تصميم الواجهة البرمجية](06-api-design.md)

## الخلاصة

- **التطبيق مقسم إلى ميزات (features)، لا إلى طبقات.** كل ميزة مجلد واحد فيه كل ما يخصها: أنواعها، وقواعدها، وعملياتها، وroutes، وأخطاؤها، واختباراتها.
- **كل ميزة لها نفس الشكل بالضبط**: `model.irq`، و`service.irq`، و`errors.irq`، و`routes/`، و`tests.http.toml`.
- **سبعة ضمانات يفرضها المترجم**، لا التوثيق:
  1. الطبقات داخل الميزة؛
  2. الحدود بين الميزات؛
  3. ملكية الجداول؛
  4. أنواع الـIDs؛
  5. القواعد النقية؛
  6. فحص المدخلات عند الحد؛
  7. `shared/` النقي.
- **AI يعمل على مجلد واحد** لأغلب المهام، ويرى البنية كاملة بـ`irq web map` بدون فتح الملفات.
- السؤال الوحيد المفتوح (`service.irq` واحد، أم ملف لكل عملية) **يُحسم بالقياس في W5**، لا بالرأي (§14).

---

## 1. شكل المشروع

```text
shop/
├── irq.toml                          ← الإعدادات (ملف واحد، 04 §7)
│
├── app/                              ← كل كود IRQ هنا فقط
│   ├── orders/                       ← ميزة   ⇒   /orders
│   │   ├── model.irq                 ←   الأنواع والقواعد النقية: OrderId، Order، Status، can_cancel()
│   │   ├── service.irq               ←   العمليات: place_order()، cancel_order()  (تجلب، تطبق القواعد، تحفظ)
│   │   ├── errors.irq                ←   أخطاء الميزة ← HTTP status: OutOfStock → 409
│   │   ├── routes/                   ←   الملف = الـURL داخل الميزة
│   │   │   ├── index.irq             ←     /orders
│   │   │   ├── [id].irq              ←     /orders/:id
│   │   │   └── [id]/
│   │   │       └── cancel.irq        ←     /orders/:id/cancel
│   │   └── tests.http.toml           ←   اختبارات HTTP للميزة (بيانات)
│   │
│   ├── products/                     ← ميزة ثانية: نفس الشكل بالضبط
│   │   └── ...
│   │
│   ├── root/                         ← ميزة خاصة: routes تحت "/" مباشرة (/، /health)
│   │   └── routes/
│   │       ├── index.irq             ←     /
│   │       └── health.irq            ←     /health
│   │
│   ├── shared/                       ← أنواع وقواعد نقية مشتركة: Money، Email، Page
│   │   └── *.irq
│   │
│   └── errors.irq                    ← الأخطاء المشتركة فقط (InvalidData → 400 ...)
│
├── db/
│   └── migrations/
│       ├── 0001_products_create.sql   ← رقم_الميزة_الوصف: الميزة المالكة في الاسم
│       └── 0002_orders_create.sql
│
├── public/                           ← ملفات ثابتة (صور، CSS)
│
└── .irq/                             ← مولّد. لا يُعدّل ولا يُرفع لـgit
    ├── routes.json
    ├── map.json
    └── openapi.json
```

## 2. ما يحتويه كل جزء

### 2.1 داخل الميزة

| الملف | السؤال | يحتوي | لا يحتوي أبداً |
| --- | --- | --- | --- |
| `model.irq` | ما شكل البيانات وما قواعدها؟ | `struct`، و`enum`، وأنواع الـID، ودوال **نقية** (قواعد الأعمال) | قدرات (`Db`، `Clock`...) أو آثار |
| `service.irq` | ماذا يفعل النظام؟ | العمليات: تجلب البيانات، وتستدعي قواعد `model`، وتحفظ. وعقود `requires`/`ensures` | أي شيء عن HTTP (`Request`، والحالات) |
| `errors.irq` | أي خطأ = أي HTTP status؟ | `match` على أخطاء هذه الميزة | منطق |
| `routes/` | ماذا يستقبل الخادم؟ | دالة لكل HTTP method، وتحويل المدخلات لأنواع مضمونة، واستدعاء `service` | SQL، أو قواعد أعمال |
| `tests.http.toml` | هل تعمل الميزة من الخارج؟ | حالات طلب ← رد متوقع | كود |

### 2.2 خارج الميزات

| المكان | يحتوي | القاعدة |
| --- | --- | --- |
| `app/root/` | routes الموقع الأساسية (`/`، `/health`) | routes فقط، وتستدعي services الميزات الأخرى |
| `app/shared/` | أنواع وقواعد نقية تستخدمها عدة ميزات | **نقي تماماً**: لا قدرات، ولا آثار، ولا اعتماد على أي ميزة (§8) |
| `app/errors.irq` | الأخطاء المشتركة (`InvalidData`، `Unauthorized`...) | الأخطاء الخاصة بميزة تبقى في ميزتها |
| `db/migrations/` | ملفات SQL مرقمة | اسم الميزة المالكة في اسم الملف (§5) |
| `public/` | ملفات ثابتة | لا كود |

## 3. التوجيه: الميزة + الملف = الـURL

| مسار الملف | الـURL |
| --- | --- |
| `app/orders/routes/index.irq` | `/orders` |
| `app/orders/routes/[id].irq` | `/orders/:id` |
| `app/orders/routes/[id]/cancel.irq` | `/orders/:id/cancel` |
| `app/order_items/routes/index.irq` | `/order-items` (الـ`_` في اسم الميزة يصير `-` في الـURL) |
| `app/root/routes/index.irq` | `/` |
| `app/root/routes/health.irq` | `/health` |

**داخل ملف الـroute:** اسم الدالة = HTTP method (`get`، `post`، `put`، `patch`، `delete`). أي `pub fn` باسم آخر خطأ مع اقتراح. والمساعدات بدون `pub`.

**النتيجة:** لإيجاد كود `DELETE /orders/7`: افتح `app/orders/routes/[id].irq`، وابحث عن `fn delete`.

## 4. قواعد الاعتماد

### 4.1 داخل الميزة

```text
   routes/*  ──▶  service.irq  ──▶  model.irq
      │                                ▲
      └────────────────────────────────┘    (routes تستخدم أنواع model مباشرة)
   errors.irq ──▶ model.irq (أسماء الأخطاء فقط)
```

- الميزة **مساحة أسماء واحدة**: `service.irq` و`routes/` ترى أسماء `model.irq` بدون بادئة.
- `model.irq` لا يرى `service` ولا `routes`.

### 4.2 بين الميزات

```text
   orders  ──use──▶  products        ✅  orders.service يستدعي products.find_product(...)
   products ──use──▶ orders          ❌  دورة: مرفوضة
```

| من ⬇ يستخدم ➡ | `model` لميزة أخرى | `service` لميزة أخرى | `routes`/`errors` لميزة أخرى | جداول ميزة أخرى |
| --- | --- | --- | --- | --- |
| ميزة | ✅ الأنواع العامة (`pub`) | ✅ الدوال العامة (`pub fn`) | ❌ | ❌ (§5) |

- الاستخدام بـ`use products`، ثم `products.Product` و`products.find_product(...)`.
- **لا دورات** بين الميزات (مفروض في اللغة اليوم).
- ما ليس `pub` في ميزة **خاص بها**: هذه واجهتها للعالم.

### 4.3 `shared/` و`root/`

- `shared/` لا يستخدم أي ميزة. والميزات كلها تستطيع استخدامه.
- `root/` يستخدم services الميزات، ولا أحد يستخدمه.

## 5. ملكية الجداول ⭐

**القاعدة:** كل جدول في قاعدة البيانات **تملكه ميزة واحدة**، و**فقط** SQL داخل تلك الميزة يقرأه أو يكتبه.

- المالك يُعرف من اسم الـmigration الذي أنشأ الجدول: `0002_orders_create.sql` ← جدول `orders` ملك ميزة `orders`.
- `irq web check` يقرأ أسماء الجداول من نصوص SQL (ممكن لأنها **حرفية** دائماً، [06 §5](06-api-design.md)) ويرفض المخالفة:

```text
E0610 app/products/service.irq:14  table `orders` belongs to feature `orders`;
      call a `pub fn` of orders.service instead of querying it here
```

**لماذا هذا أهم تطوير:** في المشاريع الكبيرة، أكبر مصدر للفوضى هو أن كل مكان يعدّل نفس الجدول، فلا تعرف من غيّر البيانات ولماذا. هنا كل تغيير على `orders` يمر من مكان واحد معروف.

## 6. أنواع الـIDs

**المشكلة:** `fn ship(order_id: i64, user_id: i64)`. تمرير المعاملين بالعكس يترجم، وهو خطأ شائع جداً في كود AI.

**القاعدة:** كل كيان له نوع ID خاص في `model.irq`، يُبنى بـstruct بحقل واحد (ممكن في اللغة اليوم):

```irq
pub struct OrderId
  value: i64

pub struct UserId
  value: i64

pub fn ship(order: OrderId, by: UserId) -> ...
```

- تمرير `UserId` حيث يُنتظر `OrderId` **لا يترجم**.
- الإطار يحوّل `[id]` في الـURL و`id` في JSON إلى النوع الصحيح تلقائياً.
- `irq web check` ينبّه عند معامل `i64` اسمه ينتهي بـ`_id` في `service` أو `routes`.

## 7. القواعد النقية منفصلة عن العمليات

| | `model.irq` (القلب النقي) | `service.irq` (الغلاف) |
| --- | --- | --- |
| يحتوي | قواعد الأعمال كدوال نقية | ترتيب العمليات: جلب ← قاعدة ← حفظ |
| مثال | `fn can_cancel(o: Order, now: Time) -> bool` | `fn cancel_order(db: Db, clock: Clock, id: OrderId) -> ...` |
| القدرات | ممنوعة | مسموحة بإعلان |
| الاختبار | بدون قاعدة بيانات، ويمكن إثباته بـ`irq verify` | بقاعدة بيانات مؤقتة |

**الضمان:** المنطق المهم (من يُسمح له، وكم الخصم، ومتى يُلغى الطلب) يبقى في دوال نقية **قابلة للإثبات**. والـservice يصير قصيراً وواضحاً: يربط فقط.

## 8. فحص المدخلات مرة واحدة عند الحد

**القاعدة:** الـroute يحوّل المدخلات الخام إلى **أنواع مضمونة** مرة واحدة، ثم كل الكود بعده يستلم قيماً صحيحة:

```irq
pub struct Quantity
  value: u32

pub fn quantity(n: u32) -> Quantity | err(InvalidQuantity)
  body:
    if n == 0 or n > 100:
      return err(InvalidQuantity)
    return ok(Quantity(value: n))
```

- الـservice يأخذ `Quantity` لا `u32`، فلا يمكن نسيان الفحص في أي مكان.
- الأنواع المشتركة (`Email`، `Money`، `Page`) في `shared/`.

## 9. الأخطاء بجانب الميزة

- كل ميزة لها `errors.irq` يحوّل **أخطاءها** إلى HTTP status.
- `app/errors.irq` للأخطاء المشتركة فقط.
- `irq web check` يضمن:
  - كل خطأ يظهر في أي route له حالة في مكان واحد بالضبط؛
  - لا خطأ معرّف في ملفين بحالتين مختلفتين.

## 10. ما يحتويه كل ملف: ترتيب ثابت

`irq fmt` يرتب أجزاء كل ملف بهذا الترتيب، فالترتيب ليس ذوقاً.

| الملف | الترتيب |
| --- | --- |
| `model.irq` | أنواع الـID ← structs ← enums ← دوال نقية عامة ← خاصة |
| `service.irq` | الدوال العامة (أبجدياً) ← الخاصة |
| ملف route | `use` ← `Path`/`Query`/`Payload` ← `get`/`post`/`put`/`patch`/`delete` ← مساعدات |
| `errors.irq` | دالة `status` واحدة |

## 11. قواعد الأسماء

| الشيء | القاعدة | صحيح | مرفوض |
| --- | --- | --- | --- |
| مجلد الميزة | `snake_case` **جمع** | `orders`، `order_items` | `Order`، `order` |
| ملف route | حروف صغيرة و`-` | `bulk-update.irq` | `BulkUpdate.irq` |
| جزء متغير | `[snake_case]` | `[order_id].irq` | `[orderId].irq` |
| struct / enum / variant | `PascalCase` مفرد | `Order`، `Pending` | `orders`، `PENDING` |
| نوع ID | `<Entity>Id` | `OrderId` | `OrderID`، `IdOrder` |
| دالة / متغير / حقل | `snake_case` | `total_price` | `totalPrice` |
| دالة service | فعل + اسم | `place_order`، `find_product` | `order`، `doIt` |
| قاعدة نقية | سؤال أو حساب | `can_cancel`، `discount_for` | `check1` |
| خطأ | `PascalCase` يصف ما حدث | `OutOfStock` | `Error1` |
| migration | `NNNN_<ميزة>_<وصف>.sql` | `0003_orders_add_status.sql` | `new.sql` |

## 12. حدود الحجم

| الشيء | تنبيه عند | السبب |
| --- | --- | --- |
| ملف | > 300 سطر | أكثر من مفهوم واحد |
| دالة | > 40 سطراً | صعبة الفهم والإثبات |
| معاملات | > 6 | استخدم struct |
| تداخل | > 4 مستويات | استخرج دالة |
| ميزات يستخدمها service واحد | > 4 | الميزة تعرف الكثير؛ راجع الحدود |

تنبيهات، و`irq web check --strict` (الافتراضي في القوالب) يجعلها أخطاء.

## 13. الخريطة

`irq web map` يطبع البنية كاملة كـJSON. هذا أول ما يقرأه AI قبل أي تعديل:

```json
{
  "features": [
    {"name": "orders", "url": "/orders", "uses": ["products", "shared"],
     "tables": ["orders"], "public": ["place_order", "cancel_order", "Order", "OrderId"],
     "routes": [
       {"method": "POST", "path": "/orders", "file": "app/orders/routes/index.irq",
        "input": {"payload": "Payload{product: ProductId, quantity: Quantity}"}, "output": "Order",
        "errors": {"OutOfStock": 409}, "effects": ["reads: db", "writes: db"], "auth": "user"}
     ]}
  ]
}
```

- `irq web map orders` يطبع ميزة واحدة: كل ما يحتاجه AI لمهمة عليها.
- `irq web map --graph` يرسم اعتماد الميزات.
- `irq web map --markdown` نسخة مقروءة للإنسان.

## 14. السؤال المفتوح: `service.irq` واحد، أم ملف لكل عملية؟

| | `service.irq` واحد (الحالي) | `actions/<عملية>.irq` |
| --- | --- | --- |
| الملفات | أقل | أكثر |
| سياق AI لمهمة واحدة | أكبر قليلاً | أصغر |
| إضافة عملية | تعديل ملف موجود | ملف جديد، فلا يمس القديم |
| الميزات الصغيرة | مناسب | ملفات صغيرة كثيرة |

**القرار:** نبدأ بـ`service.irq` واحد. في W5 نبني نفس التطبيقات المرجعية بالشكلين، ونقيس أخطاء AI على مهام تعديل، ونعتمد الأفضل بالأرقام ([09](09-testing-and-quality.md)، [10](10-roadmap.md)).

## 15. لماذا هذه الهيكلية

| فكرة معروفة | أين تظهر هنا | ما الذي نضيفه |
| --- | --- | --- |
| **Modular monolith / DDD** | الميزة = حدود واضحة، والجداول مملوكة | الحدود مفروضة بالمترجم |
| **Hexagonal / Clean architecture** | القدرات (`Db`، `Http`) هي المنافذ (ports) | بدون كود واجهات زائد: اللغة تفرضها |
| **Functional core / imperative shell** | `model` نقي، و`service` غلاف | النقاء مفحوص، والقواعد قابلة للإثبات |
| **Vertical slices** | كل الميزة في مجلد | نفس الشكل لكل ميزة |
| **Parse, don't validate** | أنواع مضمونة عند الحد | الأنواع تجعل النسيان مستحيلاً |
| **Django apps + Next.js routing** | مجلد لكل ميزة، والملف = الـURL | الاثنان معاً، مع طبقة service واضحة |

في الأطر الأخرى هذه الأفكار **انضباط** يُكسر بسهولة. هنا **قواعد ترجمة**.

## 16. ما يدخل git

| يدخل | لا يدخل |
| --- | --- |
| `irq.toml`، `app/`، `db/`، `public/` | `.irq/`، `target/`، `.env`، أي سر |

`irq web new` ينشئ `.gitignore` الصحيح، و`irq web add feature <name>` ينشئ ميزة كاملة بالشكل الصحيح.

## القرارات

| القرار | الضمان المكتسب | البديل المرفوض |
| --- | --- | --- |
| ✅ ميزات لا طبقات | كل ما يخص المهمة في مجلد واحد | طبقات (`routes/`، `services/`، `models/`): الميزة تتوزع على 3 أماكن |
| ✅ نفس الشكل لكل ميزة | AI والمبرمج يعرفان مكان كل شيء مسبقاً | شكل حر لكل ميزة |
| ✅ ملكية الجداول | كل تغيير على جدول يمر من مكان واحد | أي كود يكتب أي جدول |
| ✅ أنواع ID | تمرير ID خاطئ لا يترجم | `i64` لكل ID |
| ✅ `model` نقي | القواعد قابلة للإثبات والاختبار بلا قاعدة بيانات | منطق مختلط بالـI/O |
| ✅ أنواع مضمونة عند الحد | الفحص لا يُنسى | فحص متفرق |
| ✅ `shared/` نقي | لا "مكب utils" | مجلد مساعدات مفتوح |
| ✅ أخطاء بجانب الميزة | محلية، مع فحص عدم التعارض | ملف أخطاء واحد ضخم |
| ⚖️ ملفات أكثر | **الثمن:** 4 ملفات لكل ميزة حتى الصغيرة | ملف واحد لكل ميزة |

## أسئلة مفتوحة

- ❓ `service.irq` أم `actions/`: يُحسم بالقياس في W5 (§14).
- ❓ اختصار لبناء أنواع الـID (`OrderId(7)` بدل `OrderId(value: 7)`): يُدرس بعد تجربة W2.
