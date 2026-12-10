# IRQ benchmark

السؤال الذي يقيسه: **هل يكتب نموذج AI كوداً أصح بـIRQ منه بـPython أو Rust، للمهمة نفسها؟** هذا هو مبرر وجود اللغة. نحتاج إجابته قبل توسيعها.

## المحتوى

| الملف | الوظيفة |
| --- | --- |
| `build_tasks.py` | يعرّف 100 مهمة (45 على الأعداد والتواريخ، و25 على قوائم الأعداد، و30 على النصوص وقوائم النصوص)، ويحسب القيم المتوقعة بـoracles، ويكتب `tasks.json` |
| `tasks.json` | المهام، و755 اختباراً تركز على الحالات الحدّية (الصفر، حدود الأنواع، الفيضان) |
| `reference/{irq,python,rust}/` | حلول مرجعية مستقلة. كل لغة 755/755، وهذا يثبت صحة المهام والمقيّم |
| `run.py` | يقيّم مجلد حلول. stdlib فقط، وكل اختبار في عملية مستقلة مع timeout |
| `generate.py` | يولّد الحلول بـClaude أو Gemini مع حلقة إصلاح تعتمد على المترجم، ثم يقيّمها ويكتب تقريراً |

## التشغيل

```sh
cargo build --release -p irq

# التحقق من المهام والمقيّم
python3 bench/run.py --lang irq --solutions bench/reference/irq
python3 bench/generate.py --mock            # كل المسار بدون API

# تشغيل حقيقي (يكلّف tokens)
# في Claude Code على الويب: أضف ANTHROPIC_API_KEY كمتغير بيئة في إعدادات بيئة irq-code
# (قائمة البيئة في شريط عنوان الجلسة ← Edit)، ثم ابدأ جلسة جديدة. محلياً: export ANTHROPIC_API_KEY=...
pip install anthropic
python3 bench/generate.py --model claude-opus-5-5 --effort medium --run-id opus-medium
python3 bench/generate.py --model claude-haiku-5-5 --effort low --run-id haiku-low

# مجاناً بـGoogle Gemini (مفتاح مجاني من Google AI Studio، بدون SDK)
# الخطة المجانية لها حد بالدقيقة وباليوم: السكربت يعيد المحاولة عند 429،
# وما لم يُجب بسبب الحد يُعلَّم في التقرير ويُستبعد من المقارنة.
GEMINI_API_KEY=... python3 bench/generate.py --model gemini-flash-latest --workers 2 --run-id gemini-flash

# أثر المساعدات الخاصة بـIRQ (قارنها بنفس التشغيل بدونها)
python3 bench/generate.py --langs irq --few-shot 3 --run-id opus-fewshot
python3 bench/generate.py --langs irq --autofix --run-id opus-autofix
```

النتائج في `bench/runs/<run-id>/`: الحلول، و`generation.json` (المحاولات وtokens والـfallback)، و`results.json`، و`report.md`.

## قواعد عدالة المقارنة

- نص المهمة واحد لكل اللغات. تختلف فقط صيغة التوقيع وطريقة الإبلاغ عن الخطأ: `err(Name)` في IRQ، و`ValueError("Name")` في Python، و`Err("Name")` في Rust.
- حلقة الإصلاح تعطي النموذج **رسائل المترجم فقط**، ولا تكشف الاختبارات. عدد الجولات واحد لكل اللغات (`--repair`، والافتراضي 2).
- Python غير محدودة الأعداد، لذا عليها فرض نطاقات الأنواع يدوياً. Rust تُبنى مع `overflow-checks=on`، وIRQ تتوقف بـtrap عند الفيضان. في اللغات الثلاث يُحسب الـcrash والـtrap فشلاً.
- العينات التي خدمها نموذج fallback (بعد رفض) تُعلَّم في التقرير، ويجب استبعادها من المقارنة.

## حدود معروفة

- المهام دوال صغيرة على الأعداد والقوائم والنصوص. لا توجد مهام على structs أو IO أو برامج متعددة الوحدات، فالنتيجة لا تعمم على كل أنواع البرامج (مقياس الويب في [`web/`](web/README.md) يغطي جزءاً من ذلك).
- 100 مهمة ما زالت عدداً متوسطاً. الفروق أقل من بضع مهام ليست دالة إحصائياً، فيجب تكرار التشغيل.
- النماذج رأت Python وRust ملايين المرات، ورأت IRQ في الـprompt فقط. هذا هو الوضع الحقيقي الذي يجب أن تتغلب عليه اللغة.
