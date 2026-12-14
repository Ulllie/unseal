import 'package:flutter/animation.dart';

import 'spring.dart';

class _CurveMove extends Simulation {
  _CurveMove(this.from, this.to, this.seconds, this.curve, this.delay);

  final double from, to, seconds, delay;
  final Curve curve;

  @override
  double x(double time) => from + (to - from) * curve.transform(((time - delay) / seconds).clamp(0, 1));

  @override
  double dx(double time) => (x(time + 0.001) - x(time - 0.001)) / 0.002;

  @override
  bool isDone(double time) => time >= delay + seconds;
}

/// A number that moves to its target the way SwiftUI animates a property.
class MotionValue extends Animation<double> with AnimationWithParentMixin<double> {
  MotionValue(double value, TickerProvider vsync)
      : _target = value,
        _controller = AnimationController.unbounded(value: value, vsync: vsync, animationBehavior: AnimationBehavior.preserve);

  final AnimationController _controller;
  double _target;

  @override
  Animation<double> get parent => _controller;

  @override
  double get value => _controller.value;

  double get target => _target;

  void jump(double to) {
    _target = to;
    _controller.value = to;
  }

  /// Does nothing if the value is already on its way there.
  TickerFuture? springTo(double to, SpringSpec spring, {double delay = 0}) {
    if (to == _target) return null;
    _target = to;
    return _controller.animateWith(SpringMove(spring, value, to, _controller.velocity, delay: delay));
  }

  TickerFuture? curveTo(double to, double seconds, Curve curve, {double delay = 0}) {
    if (to == _target) return null;
    _target = to;
    return _controller.animateWith(_CurveMove(value, to, seconds, curve, delay));
  }

  /// Plays [seconds] of time from zero: for keyframes that start on an event.
  void play(double seconds) {
    _target = seconds;
    _controller.value = 0;
    _controller.animateWith(_CurveMove(0, seconds, seconds, Curves.linear, 0));
  }

  void dispose() => _controller.dispose();
}
