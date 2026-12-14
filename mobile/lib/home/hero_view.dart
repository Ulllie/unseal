import 'dart:math';

import 'package:cupertino_ui/cupertino_ui.dart';
import 'package:unseal_native/unseal_native.dart';

import '../motion/keyframes.dart';
import '../motion/motion_value.dart';
import '../motion/spring.dart';
import '../theme.dart';
import 'pull.dart';

/// The spring of every change of the main screen.
const screenSpring = SpringSpec(0.7, 0.12);

/// Shake after a failure.
final shakeFrames = Keyframes(0, const [
  Keyframe.cubic(-9, 0.08),
  Keyframe.cubic(8, 0.08),
  Keyframe.cubic(-6, 0.08),
  Keyframe.cubic(4, 0.08),
  Keyframe.cubic(-2, 0.08),
  Keyframe.cubic(0, 0.08),
]);

/// The lock breathes in as it opens.
final breathFrames = Keyframes(1, const [
  Keyframe.spring(1.07, 0.25, SpringSpec(0.5, 0.15)),
  Keyframe.spring(1, 0.45, SpringSpec(0.5, 0.3)),
]);

/// The shackle knocks when a request comes.
final knockFrames = Keyframes(0, const [Keyframe.linear(0, 0.5), Keyframe.cubic(-3.5, 0.17), Keyframe.cubic(0, 0.25)]);

/// A segment runs round the ring while iOS shows Face ID.
final orbitFrames = Keyframes(0, const [Keyframe.cubic(360, 1.1)]);

final rippleScale = Keyframes(1, const [Keyframe.linear(1, 0.35), Keyframe.cubic(1.2, 2.2), Keyframe.linear(1.2, 0.5)]);
final rippleOpacity =
    Keyframes(0, const [Keyframe.linear(0, 0.35), Keyframe.linear(0.55, 0.01), Keyframe.cubic(0, 2.19), Keyframe.linear(0, 0.5)]);
final badgeScale = Keyframes(1, const [Keyframe.linear(1, 0.9), Keyframe.cubic(1.55, 1.6), Keyframe.linear(1.55, 1.2)]);
final badgeOpacity =
    Keyframes(0, const [Keyframe.linear(0, 0.9), Keyframe.linear(0.6, 0.01), Keyframe.cubic(0, 1.59), Keyframe.linear(0, 1.2)]);

/// The picture in the centre: a ring that is always there and a lock in it.
class HeroView extends StatefulWidget {
  const HeroView({
    super.key,
    required this.phase,
    required this.countdown,
    required this.requestCount,
    required this.failureCount,
    required this.pull,
    this.byFinger = false,
  });

  final Phase phase;
  final Countdown? countdown;
  final int requestCount;
  final int failureCount;
  final ValueNotifier<Pull> pull;

  /// A finger is asked for, not a face: the ring sends waves from a fingerprint instead of looking around.
  final bool byFinger;

  static const size = 240.0;

  @override
  State<HeroView> createState() => _HeroViewState();
}

/// Something that fades in and out and, while visible, plays a loop from its own beginning.
class _Layer {
  _Layer(this.opacity);

  final MotionValue opacity;
  double startedAt = 0;

  void show(bool on, double now) {
    if (on && opacity.target == 0) startedAt = now;
    opacity.springTo(on ? 1 : 0, screenSpring);
  }
}

class _ArcLook {
  const _ArcLook(this.to, this.color, this.width, this.opacity);

  factory _ArcLook.of(Phase p) => switch (p) {
        Phase.sending => const _ArcLook(0.85, Palette.blue, 3, 1),
        Phase.success => const _ArcLook(1, Palette.green, 3.5, 1),
        _ => const _ArcLook(0, Palette.blue, 3, 0),
      };

  final double to, width, opacity;
  final Color color;

  static _ArcLook lerp(_ArcLook a, _ArcLook b, double t) => _ArcLook(
      a.to + (b.to - a.to) * t, Color.lerp(a.color, b.color, t)!, a.width + (b.width - a.width) * t, a.opacity + (b.opacity - a.opacity) * t);
}

class _RingLook {
  const _RingLook(this.color, this.width);

  factory _RingLook.of(Phase p) => switch (p) {
        Phase.idle => _RingLook(Palette.white.withValues(alpha: 0.16), 1.5),
        Phase.requested => _RingLook(Palette.blue.withValues(alpha: 0.22), 2),
        Phase.authenticating || Phase.sending => _RingLook(Palette.white.withValues(alpha: 0.09), 3),
        Phase.success => _RingLook(Palette.green.withValues(alpha: 0.22), 3.5),
        Phase.failure => _RingLook(Palette.red.withValues(alpha: 0.28), 3),
      };

  final Color color;
  final double width;

  static _RingLook lerp(_RingLook a, _RingLook b, double t) => _RingLook(Color.lerp(a.color, b.color, t)!, a.width + (b.width - a.width) * t);
}

Color _keyholeColor(Phase p) => switch (p) {
      Phase.idle => Palette.keyholeIdle,
      Phase.requested || Phase.authenticating || Phase.sending => Palette.blue,
      Phase.success => Palette.green,
      Phase.failure => Palette.red,
    };

double _heroScale(Phase p) => p == Phase.requested ? 1.04 : 1;
double _heroOffset(Phase p) => switch (p) {
      Phase.requested => -6,
      Phase.authenticating || Phase.sending => -3,
      _ => 0,
    };
bool _touch(HeroView w) => w.byFinger && w.phase == Phase.authenticating;
bool _hasBadge(Phase p) => p == Phase.requested || p == Phase.authenticating || p == Phase.sending;

class _HeroViewState extends State<HeroView> with TickerProviderStateMixin {
  late final _values = <MotionValue>[];
  MotionValue _value(double v) {
    final m = MotionValue(v, this);
    _values.add(m);
    return m;
  }

  _Layer _layer(Phase p) => _Layer(_value(widget.phase == p ? 1 : 0));

  late final scale = _value(_heroScale(widget.phase));
  late final offset = _value(_heroOffset(widget.phase));
  late final halo = _layer(Phase.idle);
  late final ttl = _layer(Phase.requested);
  late final ripple = _Layer(_value(widget.phase == Phase.requested || _touch(widget) ? 1 : 0));
  late final orbit = _Layer(_value(widget.phase == Phase.authenticating && !widget.byFinger ? 1 : 0));
  late final finger = _Layer(_value(_touch(widget) ? 1 : 0));
  late final pulse = _layer(Phase.authenticating);
  late final glow = _layer(Phase.success);
  late final badge = _Layer(_value(_hasBadge(widget.phase) ? 1 : 0));
  late final shackle = _value(widget.phase == Phase.success ? -14 : 0);

  late _RingLook _ringFrom = _RingLook.of(widget.phase), _ringTo = _ringFrom;
  late final _ringT = _value(1);
  late _ArcLook _arcFrom = _ArcLook.of(widget.phase), _arcTo = _arcFrom;
  late final _arcT = _value(1);
  late Color _keyFrom = _keyholeColor(widget.phase), _keyTo = _keyFrom;
  late final _keyT = _value(1);

  // Time since the event that started them.
  late final shake = _value(shakeFrames.duration);
  late final breath = _value(breathFrames.duration);
  late final knock = _value(knockFrames.duration);

  /// Seconds for the loops. Stands still if the user prefers less motion.
  late final clock = AnimationController.unbounded(vsync: this);
  bool reduce = false;

  /// The swipe as it was when its request left the screen.
  Pull _lastPull = Pull.none;
  late final _pullOut = _value(1);
  Countdown? countdown;

  _RingLook get ring => _RingLook.lerp(_ringFrom, _ringTo, _ringT.value);
  _ArcLook get arc => _ArcLook.lerp(_arcFrom, _arcTo, _arcT.value);
  Color get keyhole => Color.lerp(_keyFrom, _keyTo, _keyT.value)!;
  Pull get pull => widget.phase == Phase.requested ? widget.pull.value : _lastPull.release(_pullOut.value);

  late final Listenable _repaint = Listenable.merge([clock, ..._values]);

  @override
  void initState() {
    super.initState();
    countdown = widget.countdown;
    // Create every value before they are merged into one listenable.
    for (final v in [scale, offset, shackle, _ringT, _arcT, _keyT, shake, breath, knock, _pullOut]) {
      v.value;
    }
    for (final l in [halo, ttl, ripple, orbit, finger, pulse, glow, badge]) {
      l.opacity.value;
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    reduce = reduceMotion(context);
    if (reduce) {
      clock.stop();
    } else if (!clock.isAnimating) {
      clock.animateWith(_Time(clock.value));
    }
  }

  @override
  void didUpdateWidget(HeroView old) {
    super.didUpdateWidget(old);
    if (widget.countdown != null) countdown = widget.countdown;
    if (widget.requestCount != old.requestCount) knock.play(knockFrames.duration);
    if (widget.failureCount != old.failureCount) shake.play(shakeFrames.duration);
    final phase = widget.phase;
    if (phase == old.phase) return;

    if (old.phase == Phase.requested) {
      _lastPull = old.pull.value;
      _pullOut.jump(0);
      _pullOut.springTo(1, screenSpring);
    }
    scale.springTo(_heroScale(phase), screenSpring);
    offset.springTo(_heroOffset(phase), screenSpring);

    final now = clock.value;
    halo.show(phase == Phase.idle, now);
    ttl.show(phase == Phase.requested, now);
    final touch = _touch(widget);
    ripple.show(phase == Phase.requested || touch, now);
    finger.show(touch, now);
    orbit.show(phase == Phase.authenticating && !touch, now);
    pulse.show(phase == Phase.authenticating, now);
    glow.show(phase == Phase.success, now);
    if (_hasBadge(phase) && badge.opacity.target == 0) badge.startedAt = now;
    badge.opacity.springTo(_hasBadge(phase) ? 1 : 0, const SpringSpec(0.6, 0.28));

    _ringFrom = ring;
    _ringTo = _RingLook.of(phase);
    _ringT.jump(0);
    _ringT.curveTo(1, 0.55, Curves.easeInOut);

    _arcFrom = arc;
    _arcTo = _ArcLook.of(phase);
    _arcT.jump(0);
    switch (phase) {
      case Phase.sending:
        _arcT.curveTo(1, 1.2, Curves.easeOut);
      case Phase.success:
        _arcT.curveTo(1, 0.4, Curves.easeOut);
      default:
        _arcT.curveTo(1, 0.4, Curves.easeInOut);
    }

    _keyFrom = keyhole;
    _keyTo = _keyholeColor(phase);
    _keyT.jump(0);
    _keyT.curveTo(1, 0.4, Curves.easeInOut, delay: phase == Phase.requested ? 0.45 : 0);

    if (phase == Phase.success) {
      shackle.springTo(-14, const SpringSpec(0.55, 0.35), delay: 0.08);
      breath.play(breathFrames.duration);
    } else if (old.phase == Phase.success) {
      shackle.springTo(0, const SpringSpec(0.6, 0.28), delay: 0.18);
      breath.jump(breathFrames.duration);
    }
  }

  @override
  void dispose() {
    clock.dispose();
    for (final v in _values) {
      v.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
        child: RepaintBoundary(
          child: CustomPaint(
            size: const Size.square(HeroView.size),
            painter: _HeroPainter(this, Listenable.merge([_repaint, widget.pull]),
                Symbols.find('shield.lefthalf.filled', 17, SymbolWeight.semibold),
                Symbols.find('fingerprint', 17, SymbolWeight.semibold)),
          ),
        ),
      );
}

class _Time extends Simulation {
  _Time(this.start);

  final double start;

  @override
  double x(double time) => start + time;
  @override
  double dx(double time) => 1;
  @override
  bool isDone(double time) => false;
}

class _HeroPainter extends CustomPainter {
  _HeroPainter(this.s, Listenable repaint, this.shield, this.fingerprint) : super(repaint: repaint);

  final _HeroViewState s;
  final SymbolPicture? shield;
  final SymbolPicture? fingerprint;

  static const _radius = 100.0;

  Paint _stroke(Color c, double width, [double opacity = 1]) => Paint()
    ..style = PaintingStyle.stroke
    ..strokeCap = StrokeCap.round
    ..strokeWidth = width
    ..color = c.withValues(alpha: c.a * opacity.clamp(0, 1));

  @override
  void paint(Canvas canvas, Size size) {
    canvas.translate(size.width / 2, size.height / 2 + s.offset.value);
    canvas.scale(s.scale.value);
    _paintRing(canvas);
    _paintLock(canvas);
  }

  @override
  bool shouldRepaint(_HeroPainter old) => true;

  void _arc(Canvas canvas, double fraction, Paint paint) {
    if (fraction <= 0) return;
    canvas.drawArc(Rect.fromCircle(center: Offset.zero, radius: _radius), -pi / 2, 2 * pi * min(1, fraction), false, paint);
  }

  void _paintRing(Canvas canvas) {
    final now = s.clock.value;

    if (!s.reduce && s.halo.opacity.value > 0) {
      // A barely visible breath at rest: 2.6 s in, 2.6 s out.
      final u = ((now - s.halo.startedAt) / 2.6) % 2;
      final k = Curves.easeInOut.transform(u <= 1 ? u : 2 - u);
      canvas.save();
      canvas.scale(0.97 + 0.06 * k);
      canvas.drawCircle(Offset.zero, 112, _stroke(Palette.white.withValues(alpha: 0.07), 1, 0.9 * k * s.halo.opacity.value));
      canvas.restore();
    }

    final ring = s.ring;
    canvas.drawCircle(Offset.zero, _radius, _stroke(ring.color, ring.width));

    // A request: the blue arc is the time left.
    if (s.ttl.opacity.value > 0) _arc(canvas, s.countdown?.fraction ?? 0, _stroke(Palette.blue, 3, s.ttl.opacity.value));

    final arc = s.arc;
    _arc(canvas, arc.to, _stroke(arc.color, arc.width, arc.opacity));

    final pull = s.pull;
    if (pull.glowOpacity > 0 && pull.glow > 0) {
      canvas.drawCircle(
          Offset.zero,
          _radius + 10,
          _stroke(Palette.blue.withValues(alpha: 0.7 * pull.glow), 2 + 5 * pull.glow, pull.glowOpacity)
            ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 7));
    }

    if (!s.reduce && s.ripple.opacity.value > 0) {
      final t = now - s.ripple.startedAt;
      canvas.save();
      canvas.scale(rippleScale.loop(t));
      canvas.drawCircle(Offset.zero, _radius,
          _stroke(Palette.blue.withValues(alpha: 0.55), 1.5, rippleOpacity.loop(t) * s.ripple.opacity.value));
      canvas.restore();
    }

    if (!s.reduce && s.orbit.opacity.value > 0) {
      final o = s.orbit.opacity.value.clamp(0.0, 1.0);
      canvas.save();
      canvas.rotate((orbitFrames.loop(now - s.orbit.startedAt) - 90) * pi / 180);
      const tail = Color(0x000A84FF);
      final head = Palette.blue.withValues(alpha: 0.75 * o);
      final rect = Rect.fromCircle(center: Offset.zero, radius: 112);
      canvas.drawArc(
          rect,
          0,
          0.17 * 2 * pi,
          false,
          Paint()
            ..style = PaintingStyle.stroke
            ..strokeCap = StrokeCap.round
            ..strokeWidth = 2
            ..shader = SweepGradient(colors: [tail, head, head, tail, tail], stops: const [0, 61 / 360, 0.58, 0.58, 1]).createShader(rect));
      canvas.restore();
    }

    if (s.glow.opacity.value > 0) {
      canvas.drawCircle(
          Offset.zero,
          75,
          Paint()
            ..color = Palette.green.withValues(alpha: 0.16 * s.glow.opacity.value.clamp(0, 1))
            ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 30));
    }
  }

  // The lock is drawn in a 120×120 square, shown at 128×128. The right leg of the shackle is long and hidden behind
  // the body: when the lock opens the shackle rises, the left leg comes out and the right one stays inside.
  static final _shackle = Path()
    ..moveTo(41, 57)
    ..lineTo(41, 42.5)
    ..arcTo(const Rect.fromLTWH(41, 23.5, 38, 38), pi, pi, false)
    ..lineTo(79, 76);
  static const _square = Rect.fromLTWH(0, 0, 120, 120);
  static final _shacklePaint = Paint()
    ..style = PaintingStyle.stroke
    ..strokeCap = StrokeCap.round
    ..strokeWidth = 8.5
    ..shader = const LinearGradient(
            begin: Alignment.topCenter, end: Alignment.bottomCenter, colors: [Color.from(alpha: 1, red: 0.92, green: 0.92, blue: 0.92), Color.from(alpha: 1, red: 0.62, green: 0.62, blue: 0.62)])
        .createShader(_square);
  static const _body = Rect.fromLTWH(26, 53, 68, 52);
  static final _bodyPaint = Paint()
    ..shader = const LinearGradient(
            begin: Alignment.topCenter, end: Alignment.bottomCenter, colors: [Color.from(alpha: 1, red: 0.98, green: 0.98, blue: 0.99), Color.from(alpha: 1, red: 0.77, green: 0.77, blue: 0.79)])
        .createShader(_body);

  void _paintLock(Canvas canvas) {
    final pull = s.pull;
    canvas.save();
    canvas.translate(shakeFrames.at(s.shake.value), 0);
    final breath = s.breath.value;
    canvas.scale(breath >= breathFrames.duration ? 1 : breathFrames.at(breath));

    canvas.save();
    canvas.scale(128 / 120);
    canvas.translate(-60, -60);

    canvas.save();
    canvas.translate(0, s.shackle.value + (s.reduce ? 0 : -4.5 * pull.lift) + knockFrames.at(s.knock.value));
    canvas.drawPath(_shackle, _shacklePaint);
    canvas.restore();

    canvas.drawRSuperellipse(RSuperellipse.fromRectAndRadius(_body, const Radius.circular(15)), _bodyPaint);
    canvas.drawRSuperellipse(
        RSuperellipse.fromRectAndRadius(_body.deflate(0.5), const Radius.circular(14.5)),
        Paint()
          ..style = PaintingStyle.stroke
          ..strokeWidth = 1
          ..color = Palette.white.withValues(alpha: 0.55));

    var keyOpacity = 1.0;
    if (!s.reduce && s.pulse.opacity.value > 0) {
      final u = ((s.clock.value - s.pulse.startedAt) / 0.7) % 2;
      final dim = 0.55 * Curves.easeInOut.transform(u <= 1 ? u : 2 - u);
      keyOpacity = 1 - dim * s.pulse.opacity.value.clamp(0, 1);
    }
    final key = Path()
      ..addOval(Rect.fromCircle(center: const Offset(60, 74), radius: 6))
      ..addRRect(RRect.fromRectAndRadius(const Rect.fromLTWH(57.25, 76, 5.5, 13), const Radius.circular(2.75)));
    canvas.drawPath(key, Paint()..color = s.keyhole.withValues(alpha: keyOpacity));
    canvas.restore();

    _paintBadge(canvas);
    canvas.restore();
  }

  /// The icon of the app that asks, docked to the lock. Grows out of its lower right corner.
  void _paintBadge(Canvas canvas) {
    final v = s.badge.opacity.value;
    if (v <= 0) return;
    final opacity = v.clamp(0.0, 1.0);
    canvas.save();
    canvas.translate(18, 18);
    canvas.scale(0.3 + 0.7 * v);
    canvas.translate(18, 26);
    if (opacity < 1) canvas.saveLayer(null, Paint()..color = Palette.white.withValues(alpha: opacity));
    if (!s.reduce) {
      final t = s.clock.value - s.badge.startedAt;
      canvas.save();
      canvas.scale(badgeScale.loop(t));
      canvas.drawCircle(Offset.zero, 18, _stroke(Palette.blue, 2, badgeOpacity.loop(t)));
      canvas.restore();
    }
    canvas.drawCircle(Offset.zero, 18, Paint()..color = Palette.blue);
    canvas.drawCircle(Offset.zero, 18, _stroke(Palette.screen, 3));
    final finger = s.finger.opacity.value.clamp(0.0, 1.0);
    if (finger < 1) shield?.paint(canvas, Offset.zero, Palette.white.withValues(alpha: 1 - finger));
    if (finger > 0) fingerprint?.paint(canvas, Offset.zero, Palette.white.withValues(alpha: finger), scale: 0.8 + 0.2 * finger);
    if (opacity < 1) canvas.restore();
    canvas.restore();
  }
}
