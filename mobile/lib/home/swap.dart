import 'package:flutter/widgets.dart';

import '../motion/motion_value.dart';
import 'hero_view.dart' show screenSpring;

/// Replaces its content with a short slide and a fade. The old content stays as it was last built while it leaves.
/// Only a change of [phase] is animated; otherwise the new content appears at once.
class Swap extends StatefulWidget {
  const Swap({
    super.key,
    required this.id,
    required this.phase,
    required this.enterFrom,
    required this.leaveTo,
    required this.alignment,
    required this.child,
  });

  final Object id;
  final Object phase;
  final double enterFrom;
  final double leaveTo;
  final Alignment alignment;
  final Widget child;

  @override
  State<Swap> createState() => _SwapState();
}

class _Entry {
  _Entry(this.child, this.shown);

  final key = UniqueKey();
  Widget child;
  final MotionValue shown;
  bool leaving = false;
}

class _SwapState extends State<Swap> with TickerProviderStateMixin {
  late final List<_Entry> _entries = [_Entry(widget.child, MotionValue(1, this))];

  @override
  void didUpdateWidget(Swap old) {
    super.didUpdateWidget(old);
    final current = _entries.last;
    if (widget.id == old.id) {
      current.child = widget.child;
      return;
    }
    if (widget.phase == old.phase) {
      for (final e in _entries) {
        e.shown.dispose();
      }
      _entries
        ..clear()
        ..add(_Entry(widget.child, MotionValue(1, this)));
      return;
    }
    current.leaving = true;
    current.shown.springTo(0, screenSpring)?.whenComplete(() {
      if (!mounted || !_entries.remove(current)) return;
      current.shown.dispose();
      setState(() {});
    });
    _entries.add(_Entry(widget.child, MotionValue(0, this)..springTo(1, screenSpring)));
  }

  @override
  void dispose() {
    for (final e in _entries) {
      e.shown.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Stack(
        alignment: widget.alignment,
        clipBehavior: Clip.none,
        children: [
          for (final e in _entries)
            IgnorePointer(
              key: e.key,
              ignoring: e.leaving,
              child: ExcludeSemantics(
                excluding: e.leaving,
                child: AnimatedBuilder(
                  animation: e.shown,
                  child: e.child,
                  builder: (context, child) => Opacity(
                    opacity: e.shown.value.clamp(0, 1),
                    child: Transform.translate(
                      offset: Offset(0, (1 - e.shown.value) * (e.leaving ? widget.leaveTo : widget.enterFrom)),
                      child: child,
                    ),
                  ),
                ),
              ),
            ),
        ],
      );
}
