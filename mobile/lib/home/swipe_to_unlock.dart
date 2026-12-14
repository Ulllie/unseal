import 'dart:async';
import 'dart:math';

import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';
import 'package:unseal_native/unseal_native.dart';

import '../motion/motion_value.dart';
import '../motion/spring.dart';
import '../strings.dart';
import '../theme.dart';
import 'pull.dart';

/// What the finger feels. The patterns themselves are native.
abstract interface class SwipeFeel {
  void prepare();
  void begin();
  void update(double progress);
  void cancel();
  void finish();
  void stop();
}

/// The confirming slider. [onPull] tells the ring and the lock how far it has gone.
class SwipeToUnlock extends StatefulWidget {
  const SwipeToUnlock({
    super.key,
    required this.enabled,
    required this.biometryName,
    required this.biometrySymbol,
    required this.feel,
    required this.onPull,
    required this.onConfirm,
  });

  final bool enabled;
  final String biometryName;
  final String biometrySymbol;
  final SwipeFeel feel;
  final ValueChanged<Pull> onPull;
  final VoidCallback onConfirm;

  static const height = 64.0;
  static const inset = 5.0;
  static const knob = height - inset * 2;

  /// Letting go this close to the end counts as the whole way.
  static const releaseThreshold = 0.88;

  @override
  State<SwipeToUnlock> createState() => _SwipeToUnlockState();
}

/// Every property that follows the swipe. On release each of them goes back from where it is, in a straight line,
/// instead of replaying the swipe backwards.
class _Look {
  const _Look._(this.v);

  factory _Look(double p) => _Look._([
        p, // position of the knob and length of the trail
        min(1, p * 6), // opacity of the trail
        max(0, 1 - p * 2.2), // opacity of the text
        0.25 + 0.5 * p, // shadow of the knob
        1 - min(1, p * 1.8), // opacity of the arrow
        (p * 2.5 - 0.6).clamp(0, 1), // opacity of the biometry symbol
      ]);

  final List<double> v;

  double get position => v[0];
  double get trail => v[1].clamp(0, 1);
  double get text => v[2].clamp(0, 1);
  double get shadow => v[3].clamp(0, 1);
  double get arrow => v[4].clamp(0, 1);
  double get biometry => v[5].clamp(0, 1);

  static _Look lerp(_Look a, _Look b, double t) => _Look._([for (var i = 0; i < a.v.length; i++) a.v[i] + (b.v[i] - a.v[i]) * t]);
}

class _SwipeToUnlockState extends State<SwipeToUnlock> with TickerProviderStateMixin {
  double _progress = 0;
  _Look _from = _Look(0), _to = _Look(0);
  late final _t = MotionValue(1, this)..addListener(_moved);
  late final _press = MotionValue(0, this);

  /// Progress where the touch began; null while the finger is not on the knob.
  double? _start;
  double _startX = 0;
  int? _pointer;
  bool _done = false;
  Pull _pull = Pull.none;

  _Look get _look => _Look.lerp(_from, _to, _t.value);

  @override
  void initState() {
    super.initState();
    _t.value;
    widget.feel.prepare();
    // The ring listens, and it is being built right now.
    SchedulerBinding.instance.addPostFrameCallback((_) {
      if (mounted) widget.onPull(Pull.none);
    });
  }

  @override
  void dispose() {
    widget.feel.stop();
    _t.dispose();
    _press.dispose();
    super.dispose();
  }

  void _moved() {
    if (mounted && !_done && _start == null) widget.onPull(_pull.release(_t.value));
  }

  void _set(double p) {
    _progress = p;
    _pull = Pull(p);
    _from = _to = _Look(p);
    _t.jump(1);
    widget.onPull(_pull);
    setState(() {});
  }

  void _down(PointerDownEvent e) {
    if (_pointer != null || _done || !widget.enabled) return;
    _pointer = e.pointer;
    _start = _progress;
    _startX = e.position.dx;
    _press.springTo(1, const SpringSpec(0.25, 0.3));
    widget.feel.begin();
    _set(_progress);
  }

  void _move(PointerMoveEvent e, double travel) {
    // A finger still down goes on reporting after another request has taken the place of this one.
    if (!mounted || e.pointer != _pointer || _done) return;
    _set((_start! + (e.position.dx - _startX) / travel).clamp(0, 1));
    widget.feel.update(_progress);
    if (_progress >= 1) _confirm();
  }

  void _up(PointerEvent e) {
    if (!mounted || e.pointer != _pointer) return;
    _pointer = null;
    _press.springTo(0, const SpringSpec(0.25, 0.3));
    final wasDone = _done;
    setState(() => _start = null);
    if (wasDone) return;
    if (_progress >= SwipeToUnlock.releaseThreshold) return _confirm();
    widget.feel.cancel();
    _from = _look;
    _to = _Look(0);
    _progress = 0;
    _t.jump(0);
    if (reduceMotion(context)) {
      _t.curveTo(1, 0.2, Curves.easeOut);
    } else {
      _t.springTo(1, const SpringSpec(0.45, 0.25));
    }
  }

  void _confirm() {
    if (_done || !widget.enabled) return;
    setState(() => _done = true);
    widget.feel.finish();
    _from = _look;
    _to = _Look(1);
    _progress = 1;
    _t.jump(0);
    unawaited(_t.curveTo(1, 0.12, Curves.easeOut));
    widget.onConfirm();
  }

  @override
  Widget build(BuildContext context) {
    final shimmer = !reduceMotion(context) && _start == null && !_done;
    return Semantics(
      button: true,
      enabled: widget.enabled,
      label: Strings.unlock,
      hint: Strings.biometryWillOpen(widget.biometryName),
      onTap: _confirm,
      excludeSemantics: true,
      child: SizedBox(
        height: SwipeToUnlock.height,
        child: LayoutBuilder(builder: (context, box) {
          final travel = max(1.0, box.maxWidth - SwipeToUnlock.height);
          return AnimatedBuilder(
            animation: Listenable.merge([_t, _press]),
            child: FittedBox(fit: BoxFit.scaleDown, child: _ShimmerText(Strings.swipeToUnlock, active: shimmer)),
            builder: (context, text) {
              final look = _look;
              final knobX = SwipeToUnlock.inset + travel * look.position;
              const reach = SwipeToUnlock.knob + 20;
              return Stack(clipBehavior: Clip.none, children: [
                Positioned.fill(
                  child: DecoratedBox(
                    decoration: ShapeDecoration(
                      color: Palette.white.withValues(alpha: 0.08),
                      shape: StadiumBorder(side: BorderSide(color: Palette.white.withValues(alpha: 0.1))),
                    ),
                  ),
                ),
                Positioned.fill(
                  left: SwipeToUnlock.height + 6,
                  right: 18,
                  child: Transform.translate(
                    offset: Offset(look.position * 24, 0),
                    child: Opacity(opacity: look.text, child: Center(child: text)),
                  ),
                ),
                if (look.trail > 0)
                  Positioned(
                    left: 0,
                    top: 0,
                    bottom: 0,
                    width: max(0, SwipeToUnlock.height + travel * look.position),
                    child: Opacity(
                      opacity: look.trail,
                      child: DecoratedBox(
                        decoration: ShapeDecoration(
                          gradient: LinearGradient(colors: [Palette.blue.withValues(alpha: 0.35), Palette.blue]),
                          shape: const StadiumBorder(),
                        ),
                      ),
                    ),
                  ),
                Positioned(
                  left: knobX - 10,
                  top: SwipeToUnlock.inset - 10,
                  width: reach,
                  height: reach,
                  child: Listener(
                    behavior: HitTestBehavior.opaque,
                    onPointerDown: _down,
                    onPointerMove: (e) => _move(e, travel),
                    onPointerUp: _up,
                    onPointerCancel: _up,
                    child: Center(child: Transform.scale(scale: 1 + 0.06 * _press.value, child: _knob(look))),
                  ),
                ),
              ]);
            },
          );
        }),
      ),
    );
  }

  /// On the way the arrow turns into the symbol of the biometrics.
  Widget _knob(_Look look) => Container(
        width: SwipeToUnlock.knob,
        height: SwipeToUnlock.knob,
        decoration: BoxDecoration(
          shape: BoxShape.circle,
          color: Palette.white,
          boxShadow: [BoxShadow(color: Palette.blue.withValues(alpha: look.shadow), blurRadius: max(0, 6 + 12 * look.position))],
        ),
        child: Stack(alignment: Alignment.center, children: [
          Transform.translate(
            offset: Offset(look.position * 14, 0),
            child: Opacity(
              opacity: look.arrow,
              child: const SystemSymbol('chevron.right', size: 22, weight: SymbolWeight.semibold, color: Palette.blue),
            ),
          ),
          Transform.scale(
            scale: 0.6 + 0.4 * look.position,
            child: Opacity(
              opacity: look.biometry,
              child: SystemSymbol(widget.biometrySymbol, size: 22, weight: SymbolWeight.semibold, color: Palette.blue),
            ),
          ),
        ]),
      );
}

/// A glint runs along the text and shows the direction.
class _ShimmerText extends StatefulWidget {
  const _ShimmerText(this.text, {required this.active});

  final String text;
  final bool active;

  @override
  State<_ShimmerText> createState() => _ShimmerTextState();
}

class _ShimmerTextState extends State<_ShimmerText> with SingleTickerProviderStateMixin {
  late final _run = AnimationController(vsync: this, duration: const Duration(milliseconds: 2400));

  @override
  void initState() {
    super.initState();
    if (widget.active) _run.repeat();
  }

  @override
  void didUpdateWidget(_ShimmerText old) {
    super.didUpdateWidget(old);
    if (widget.active == old.active) return;
    widget.active ? _run.repeat() : _run.stop();
  }

  @override
  void dispose() {
    _run.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final text = Text(widget.text,
        maxLines: 1, textScaler: TextScaler.noScaling, style: systemFont(15, weight: FontWeight.w600, color: Palette.white.withValues(alpha: 0.5)));
    if (!widget.active) return text;
    return Stack(children: [
      text,
      AnimatedBuilder(
        animation: _run,
        child: text,
        builder: (context, child) => ShaderMask(
          blendMode: BlendMode.dstIn,
          shaderCallback: (r) {
            final x = r.width * (-0.5 + 1.7 * _run.value);
            return const LinearGradient(colors: [Color(0x00FFFFFF), Palette.white, Color(0x00FFFFFF)])
                .createShader(Rect.fromLTWH(r.left + x, r.top, r.width * 0.5, r.height));
          },
          child: child,
        ),
      ),
    ]);
  }
}
