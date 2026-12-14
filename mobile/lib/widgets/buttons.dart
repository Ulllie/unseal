import 'package:flutter/widgets.dart';

import '../motion/motion_value.dart';
import '../motion/spring.dart';
import '../theme.dart';

/// Follows the finger with the spring of SwiftUI buttons; [builder] gets 0 (released) to 1 (pressed).
class Pressable extends StatefulWidget {
  const Pressable({super.key, required this.onPressed, required this.builder, this.label, this.animated = true});

  final VoidCallback? onPressed;
  final Widget Function(BuildContext context, double pressed) builder;

  /// For VoiceOver, when the content has no text.
  final String? label;
  final bool animated;

  @override
  State<Pressable> createState() => _PressableState();
}

class _PressableState extends State<Pressable> with SingleTickerProviderStateMixin {
  late final _pressed = MotionValue(0, this);

  void _set(bool down) {
    final to = down ? 1.0 : 0.0;
    widget.animated ? _pressed.springTo(to, const SpringSpec(0.25, 0)) : _pressed.jump(to);
  }

  @override
  void dispose() {
    _pressed.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Semantics(
        button: true,
        enabled: widget.onPressed != null,
        label: widget.label,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: widget.onPressed,
          onTapDown: widget.onPressed == null ? null : (_) => _set(true),
          onTapUp: (_) => _set(false),
          onTapCancel: () => _set(false),
          child: AnimatedBuilder(animation: _pressed, builder: (context, _) => widget.builder(context, _pressed.value)),
        ),
      );
}

class FilledCapsuleButton extends StatelessWidget {
  const FilledCapsuleButton({super.key, required this.icon, required this.text, required this.onPressed});

  final Widget icon;
  final String text;
  final VoidCallback? onPressed;

  @override
  Widget build(BuildContext context) => Pressable(
        onPressed: onPressed,
        builder: (context, p) => Opacity(
          opacity: (1 - 0.15 * p).clamp(0, 1),
          child: Transform.scale(
            scale: 1 - 0.03 * p,
            child: Container(
              height: 52,
              alignment: Alignment.center,
              decoration: const ShapeDecoration(color: Palette.blue, shape: StadiumBorder()),
              child: Row(mainAxisSize: MainAxisSize.min, children: [
                icon,
                const SizedBox(width: 8),
                Text(text, style: systemFont(17, weight: FontWeight.w600)),
              ]),
            ),
          ),
        ),
      );
}

class TintedCapsuleButton extends StatelessWidget {
  const TintedCapsuleButton({super.key, required this.text, required this.onPressed});

  final String text;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => Pressable(
        onPressed: onPressed,
        builder: (context, p) => Transform.scale(
          scale: 1 - 0.03 * p,
          child: Container(
            constraints: const BoxConstraints(minWidth: 168, minHeight: 46),
            padding: const EdgeInsets.symmetric(horizontal: 28),
            decoration: ShapeDecoration(color: Palette.blue.withValues(alpha: 0.18 + 0.12 * p.clamp(0, 1)), shape: const StadiumBorder()),
            child: Center(widthFactor: 1, heightFactor: 1, child: Text(text, style: systemFont(17, weight: FontWeight.w600, color: Palette.blue))),
          ),
        ),
      );
}

class PlainTextButton extends StatelessWidget {
  const PlainTextButton({super.key, required this.text, required this.onPressed});

  final String text;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => Pressable(
        onPressed: onPressed,
        animated: false,
        builder: (context, p) => Opacity(
          opacity: 1 - 0.5 * p,
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 10, horizontal: 24),
            child: Text(text, style: systemFont(17, color: Palette.label2)),
          ),
        ),
      );
}
