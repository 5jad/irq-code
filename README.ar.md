<div dir="rtl">

<div align="center">

# IRQ

**لغة برمجة صغيرة وصارمة، مصممة حتى يكون الكود الذي يكتبه الذكاء الاصطناعي سهل الفحص وصعب
الخطأ الصامت.**

[![CI](https://github.com/5jad/irq-code/actions/workflows/ci.yml/badge.svg)](https://github.com/5jad/irq-code/actions/workflows/ci.yml)
![version](https://img.shields.io/badge/version-1.0.0--rc.1-blue)
![rust](https://img.shields.io/badge/rust-1.88%2B-orange)
![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-lightgrey)

[**دليل اللغة الشامل**](docs/guide.md) ·
[المواصفة](docs/spec.md) ·
[دليل النماذج](docs/llm/irq-llm-guide.md) ·
[الـbenchmark](bench/README.md) ·
[English](README.md)

</div>

---

</div>

```irq
mod bank

pub fn withdraw(balance: u64, amount: u64) -> u64 | err(InsufficientFunds)
  requires: amount > 0
  ensures: result < balance
  body:
    if amount > balance:
      return err(InsufficientFunds)
    return ok(balance - amount)
```

```console
$ irq run bank.irq withdraw 100 30
{"status":"ok","value":70}
$ irq run bank.irq withdraw 100 300
{"status":"err","error":"InsufficientFunds"}
$ irq run bank.irq withdraw 100 0
{"status":"trap","trap":"ContractViolation"}
$ irq verify bank.irq
{"status":"ok","kind":"verify","solver":true,"functions":[{"function":"withdraw","obligations":1,"verdict":"proven"}]}
```

<div dir="rtl">

## لماذا IRQ؟

نماذج اللغة تكتب الكود بسرعة، لكن أخطاءها هادئة: قيمة `None` لم تُعالج، أو عدد صحيح التف
بصمت، أو مسار ملف خرج عن مجلده، أو خطأ لم يفحصه أحد. صُممت IRQ حتى **لا تُترجم هذه الأخطاء
أصلاً، أو توقف البرنامج بوضوح**، وحتى يستطيع النموذج إصلاح كوده بقراءة رد المترجم.

| الميزة | ماذا تعني |
| --- | --- |
| **الخطأ جزء من النوع** | `-> u32 \| err(NotADigit)`. الاستدعاء الذي قد يفشل لا يُستخدم قبل معالجته بـ`try` أو `match`. لا استثناءات ولا `null`. |
| **الحساب لا يلتف** | الفيضان والقسمة على صفر والفهرس خارج الحدود توقف البرنامج (trap). و`checked_add` وأخواتها تحول الفيضان إلى خطأ عادي عندما يكون متوقعاً. |
| **عقود تعمل ويمكن إثباتها** | `requires`/`ensures` تُفحص وقت التشغيل، و`irq verify` يثبتها لكل المدخلات بـZ3، أو يعطي مثالاً مضاداً حقيقياً. |
| **لا صلاحيات محيطة** | الملفات متاحة فقط عبر قدرة `Dir` يمنحها المضيف، و`reads: fs`/`writes: fs` مفروضة على كل سلسلة الاستدعاءات. |
| **كل شيء قيمة** | القوائم والنصوص والـstructs تُنسخ عند الإسناد: لا aliasing ولا مراجع. |
| **طريقة واحدة للكتابة** | نوع صريح لكل `let`، وحلقة لكل غرض، وتنسيق قانوني واحد (`irq fmt`). |
| **مصممة للآلة أيضاً** | كل أمر يطبع JSON بأكواد ثابتة ومواقع دقيقة وإصلاحات آلية (`irq fix`)، وقواعد GBNF لتقييد توليد النموذج. |

> IRQ تجربة بسؤال قابل للقياس: **هل تكتب النماذج كوداً أصح بـIRQ منه بـPython أو Rust؟**
> الـ[benchmark](bench/README.md) الذي يجيب عنه جاهز (100 مهمة و755 اختباراً للحالات الحدية،
> مع حلول مرجعية باللغات الثلاث)، وتشغيله الأول على نماذج حقيقية هو شرط إصدار 1.0.

## البدء السريع

نزّل `irq` لـLinux أو macOS أو Windows من صفحة [الإصدارات](https://github.com/5jad/irq-code/releases)،
أو ابنه بـ[Rust 1.88 أو أحدث](https://rustup.rs). تشغيل البرامج وبناؤها يحتاج `rustc`، أما
`irq interpret` فلا. وZ3 اختياري (لـ`irq verify` فقط).

</div>

```sh
git clone https://github.com/5jad/irq-code.git
cd irq-code
cargo install --locked --path crates/irq-cli     # يثبت الأمر irq
```

<div dir="rtl">

اكتب `hello.irq`:

</div>

```irq
mod hello

pub fn greet(name: str) -> str
  body:
    return "Hello, " + name + "!"
```

```sh
irq check hello.irq                 # {"status":"ok",...}
irq run hello.irq greet عالم        # {"status":"ok","value":"Hello, عالم!"}
irq interpret hello.irq greet IRQ   # نفس النتيجة بالمفسّر المرجعي بدون rustc
```

<div dir="rtl">

بعدها اقرأ **[دليل اللغة الشامل](docs/guide.md)**: يشرح كل ميزة بأمثلة مختبرة، وكل الأدوات،
وكل أكواد الأخطاء، والأخطاء الشائعة، ووصفات جاهزة.

## الأدوات

| الأمر | الوظيفة |
| --- | --- |
| `irq check file.irq` | فحص وحدة واحدة، والتشخيصات بصيغة JSON |
| `irq check-project dir` | فحص مشروع متعدد الوحدات (`irq.toml`) |
| `irq run file.irq fn args...` | ترجمة عبر Rust وتشغيل دالة |
| `irq interpret file.irq fn args...` | تشغيل بالمفسّر المرجعي |
| `irq run-project dir module fn args...` | تشغيل دالة من مشروع |
| `irq verify file.irq` | إثبات العقود بـZ3: `proven` أو `refuted` مع مثال مضاد أو `unknown` |
| `irq fmt file.irq` | التنسيق القانوني (يحفظ التعليقات) |
| `irq fix [--write] file.irq` | تطبيق الإصلاحات الآلية من التشخيصات (طباعة، أو حفظ في الملف مع `--write`) |
| `irq lsp` | خادم لغة للمحررات: تشخيصات، تنسيق، الانتقال للتعريف، hover |
| `irq mcp` | خادم MCP لوكلاء الذكاء الاصطناعي: يفحص الكود، ويبيّن الصلاحيات اللي يحتاجها قبل التشغيل، ويشغّله بس بالصلاحيات الممنوحة داخل sandbox ([`docs/mcp.md`](docs/mcp.md)) |
| `irq prompt` | طباعة الدليل المختصر لوضعه في prompt النموذج |

النتيجة سطر JSON واحد، وأكواد الخروج: `0` نجاح، `1` خطأ معلن أو خطأ ترجمة، `2` استخدام
خاطئ، `3` trap، `4` تجاوز الوقت. إعداد المحررات في [`docs/editors.md`](docs/editors.md).

## لوكلاء الذكاء الاصطناعي

- ضع خرج `irq prompt` ([`docs/llm/irq-llm-guide.md`](docs/llm/irq-llm-guide.md)) في
  system prompt، فهو يصف اللغة كلها بنحو 200 سطر.
- قيّد التوليد بـ[`docs/llm/irq.gbnf`](docs/llm/irq.gbnf) (صيغة llama.cpp).
- الحلقة: توليد ← `irq check` ← قراءة `diagnostics` (أو `irq fix`) ← تكرار ← `irq run` أو
  `irq verify`.
- قائمة القواعد الكاملة في [الدليل، §23](docs/guide.md#23-rules-for-ai-code-generators).

## الحالة

IRQ في الإصدار **1.0.0-rc.1**، أول نسخة مرشّحة لـ1.0. اللغة هي اللي راح تتجمّد بـ1.0
([سياسة التوافق](docs/release-1.0.md))، وقبل 1.0 بس إصلاحات. و1.0 النهائي ينتظر تشغيل
الـbenchmark على نماذج حقيقية. كل تغيير مسجل في [`CHANGELOG.md`](CHANGELOG.md).

- **يعمل الآن:**
  - الأعداد الصحيحة و`bool` و`str` والقوائم والـmaps المرتبة والـstructs والـenums مع `match` شامل، و`opt<T>` بدل `null`؛
  - الوحدات والأخطاء الصريحة والعقود؛
  - JSON، وقدرات الملفات والطرفية والبيئة والوقت، وبرامج سطر الأوامر (`irq build --bin`)؛
  - الأعداد العشرية (`dec` و`f64`)، والدوال والـstructs والـenums العامة، والأنواع الجديدة (`type Email = str`)؛
  - إثبات الكود بـ`irq verify`، ومعه الحلقات؛
  - المنسق وLSP، وإطار الويب `irq-web`.
- **غير موجود بعد:** الـtraits، والـtuples، و`char`، و`irq verify` للقوائم والنصوص والـenums.
  انظر [خارطة الطريق](TODO.md) و[الطريق إلى 1.0](docs/release-1.0.md).
- **الأمان:** حصر الملفات على مستوى اللغة، لا sandbox على مستوى نظام التشغيل. اقرأ
  [`docs/threat-model.md`](docs/threat-model.md).

## خطة إطار العمل

دراسة كاملة لإطار `irq-web`: اختيار المنصة، والمعمارية، وهيكل المشروع، وخارطة الطريق، في
[`docs/framework/`](docs/framework/00-README.md).

## IRQ AI

موقع محادثة عربي أولاً، مكتوب بلغة IRQ وإطار `irq-web`: كل جواب بيه حساب يجي ويا
برنامج IRQ ينفحص وينشغل بعزل كامل وتنثبت عقوده، ويطلع تحت الجواب «إيصال إثبات». اقرأ
[`irq-ai/README.md`](irq-ai/README.md).

## المساهمة

</div>

```sh
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

<div dir="rtl">

أي تغيير في اللغة يحتاج في نفس الـpull request:

- تحديث المواصفة؛
- اختبارات للشكل المقبول والشكل المرفوض؛
- تطابق المفسّر والـRust backend.

## الترخيص

[Apache-2.0](LICENSE-APACHE) أو [MIT](LICENSE-MIT) حسب اختيارك. أي مساهمة تقدمها تُرخَّص
بالطريقة نفسها، ما لم تذكر غير ذلك.

</div>
