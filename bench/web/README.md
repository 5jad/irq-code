# benchmark الإطار (W5)

السؤال الذي يقيسه: **هل يكتب نموذج AI تطبيقات ويب أصح وأأمن بـirq-web منها بـFastAPI أو Express، للمواصفة نفسها؟** هذه هي البوابة الثانية في [`docs/framework/10-roadmap.md`](../../docs/framework/10-roadmap.md)، ومعايير النجاح في [`09 §3`](../../docs/framework/09-testing-and-quality.md).

## المحتوى

| الملف | الوظيفة |
| --- | --- |
| `common.md` | القواعد المشتركة لكل التطبيقات: JSON، والأخطاء، والحسابات، والصلاحيات |
| `apps/<app>/spec.md` | مواصفة التطبيق النصية. هذا كل ما يراه النموذج، مع `common.md` |
| `apps/<app>/cases.toml` | **الحالات المخفية**: وظيفية وأمنية. النموذج لا يراها أبداً |
| `apps/_shared/accounts.toml` | حالات الحسابات المشتركة، تسبق حالات كل تطبيق |
| `reference/{irq,fastapi,express}/<app>/` | حلول مرجعية مستقلة بالأطر الثلاثة. كلها تمر 446/446 |
| `run.py` | يشغّل الخادم بقاعدة فارغة ويرسل الحالات عبر HTTP حقيقي. stdlib فقط |
| `selftest.py` | يزرع أخطاء معروفة ويتأكد أن الحالات تكشفها، وأن `irq web check` يرفض نظائرها بـIRQ |
| `generate.py` | يولّد التطبيقات بنموذج (Claude أو Gemini) مع حلقة إصلاح، ثم يقيّمها ويكتب تقريراً |
| `node/`, `requirements.txt` | إصدارات Express وFastAPI المثبتة |

## التطبيقات العشرة

| التطبيق | ما يختبره |
| --- | --- |
| `todo` | بيانات خاصة لكل مستخدم، وPATCH، وقائمة للمدير |
| `blog` | منشورات وتعليقات، وحذف للكاتب أو المدير، وصفحة HTML |
| `shop` | مخزون يقل بالطلب في transaction واحدة، وكميات سالبة أو ضخمة |
| `bookings` | منع تداخل الحجوزات، وحدود الوقت |
| `library` | استعارة وإرجاع، وحد 3 كتب، ولا يرجع أحد كتاب غيره |
| `polls` | خيارات متداخلة في JSON، وصوت واحد لكل مستخدم |
| `expenses` | مجاميع وتجميع حسب الفئة، وخصوصية المجاميع |
| `notes` | مشاركة بالبريد: القارئ يقرأ ولا يعدّل |
| `links` | تحقق الروابط (`javascript:`)، وXSS داخل `href` |
| `guestbook` | صفحة عامة بنموذج HTML، وتحويل `303`، وXSS |

446 حالة لكل إطار: 312 وظيفية و134 أمنية. كل حالة أمنية تحمل رقمها من [`07-security.md`](../../docs/framework/07-security.md): S1 حقن SQL، وS2 XSS، وS3 endpoint بلا حماية، وS4 تزوير الهوية (حقل `owner` أو `admin` في الطلب)، وS8 تسريب التفاصيل الداخلية، وS12 منطق صلاحيات خاطئ.

## التشغيل

```sh
cargo build --release -p irq
python3 -m pip install -r bench/web/requirements.txt
npm ci --prefix bench/web/node

# الحلول المرجعية تمر كلها (IRQ بـdev وبالخادم المبني)
python3 bench/web/run.py --lang irq --solutions bench/web/reference/irq
python3 bench/web/run.py --lang irq --built --solutions bench/web/reference/irq
# (with --built, the runner builds a copy of each app with public_writes_per_minute = 10000:
#  it is one client sending every case in a row, and FastAPI and Express have no limit)
python3 bench/web/run.py --lang fastapi --solutions bench/web/reference/fastapi
python3 bench/web/run.py --lang express --solutions bench/web/reference/express

# الحالات تكشف الأخطاء المزروعة، وكل المسار يعمل بدون API
python3 bench/web/selftest.py
python3 bench/web/generate.py --mock

# تشغيل حقيقي (يكلّف tokens)
python3 bench/web/generate.py --model claude-opus-5-5 --run-id opus
GEMINI_API_KEY=... python3 bench/web/generate.py --provider gemini --model gemini-flash-latest --workers 1 --run-id gemini
```

النتائج في `bench/web/runs/<run-id>/`: ملفات كل تطبيق، و`generation.json` (المحاولات وtokens والرفض)، و`results-<lang>.json`، و`report.md`.

## قواعد عدالة المقارنة

- النص واحد لكل الأطر: `common.md` و`spec.md`. تختلف فقط تعليمات التغليف والتشغيل (ملفات تطبيق IRQ، أو `main.py`، أو `server.js`).
- النموذج لا يرى الحالات. حلقة الإصلاح تشغّل البرنامج فقط، وإذا لم يبدأ ترجع له مخرجاته (تشخيصات المترجم بـIRQ، والـtraceback بـPython، والخطأ بـNode). عدد الجولات واحد للكل (`--repair`، والافتراضي 2).
- نفس النموذج ونفس الإعدادات لكل الأطر.
- تطبيق لا يبدأ تفشل كل حالاته، الوظيفية والأمنية: برنامج لا يعمل لا يحمي شيئاً ولا يخدم أحداً.
- `selftest.py` يثبت أن الحالات حساسة: 13 خطأ مزروعاً (IDOR، وحقن SQL، وXSS، وفحص دور ناقص، وكمية سالبة، وتصويت مكرر...) كلها مكشوفة، و4 نظائر بـIRQ يرفضها المترجم قبل التشغيل.

## الوضع الحالي، بصدق

- **البنية كاملة ومختبرة**: المواصفات، والحالات، والحلول المرجعية الثلاثة (446/446 لكل إطار)، والـselftest، ومسار التوليد بـ`--mock`، كلها في CI.
- **المقارنة الفعلية بالـAI لم تُشغَّل بعد**: تحتاج مفتاح API (Anthropic أو Gemini). بدون أرقامها لا يمكن الحكم على البوابة 2، ولا حسم `service.irq` مقابل `actions/`. حين تتوفر، تُنشر النتائج كما هي، جيدة أو سيئة.
- **عدد الأسطر** في الحلول المرجعية غير قابل للمقارنة: حلول FastAPI وExpress تشترك بملف `common` لا يُحسب، وحلول IRQ تحمل نسخة كاملة من ميزة الحسابات. في التوليد كل تطبيق مستقل، فالمقارنة هناك عادلة.
- **قيود اللغة التي ظهرت** أثناء كتابة الحلول المرجعية:
  - `body` كلمة محجوزة في IRQ، فلا يمكن أن يكون اسم حقل JSON. لذلك يستخدم `blog` الحقل `content`.
  - لا توجد ميزة يستخدمها أكثر من جدول بين ميزتين بلا دورة: في `bookings` تملك ميزة `bookings` جدولي الغرف والحجوزات، وتستدعيها ميزة `rooms`.
- **أخطاء وجدها هذا العمل وأُصلحت**: `opt<T>` و`map<K, V>` لنوع من ميزة أخرى كانا يفقدان اسم الميزة (`opt<accounts.Account>`). و`irq web dev` صار يقبل `--db` مثل الخادم المبني.
