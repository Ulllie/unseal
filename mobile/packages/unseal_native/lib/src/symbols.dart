import 'dart:ui' as ui;

import 'package:flutter/widgets.dart';

import 'messages.g.dart';

/// A symbol drawn by the system, as a white mask to be tinted.
class SymbolPicture {
  const SymbolPicture(this.image, this.size);

  final ui.Image image;
  final Size size;

  void paint(Canvas canvas, Offset center, Color color, {double scale = 1}) {
    canvas.drawImageRect(
      image,
      Offset.zero & Size(image.width.toDouble(), image.height.toDouble()),
      Rect.fromCenter(center: center, width: size.width * scale, height: size.height * scale),
      Paint()
        ..filterQuality = FilterQuality.medium
        ..colorFilter = ColorFilter.mode(color, BlendMode.srcIn),
    );
  }
}

typedef SymbolKey = (String name, double size, SymbolWeight weight);

/// System symbols by name, size and weight. Load the ones a screen needs before it appears.
abstract final class Symbols {
  static final Map<SymbolKey, SymbolPicture> _cache = {};

  static Future<void> load(PlatformUiApi api, Iterable<SymbolKey> keys) => Future.wait(keys.where((k) => !_cache.containsKey(k)).map((k) async {
        final s = await api.symbol(k.$1, k.$2, k.$3);
        if (s == null) return;
        final codec = await ui.instantiateImageCodec(s.png);
        _cache[k] = SymbolPicture((await codec.getNextFrame()).image, Size(s.width, s.height));
      }));

  static SymbolPicture? find(String name, double size, SymbolWeight weight) => _cache[(name, size, weight)];
}

class SystemSymbol extends StatelessWidget {
  const SystemSymbol(this.name, {super.key, required this.size, this.weight = SymbolWeight.regular, required this.color});

  final String name;
  final double size;
  final SymbolWeight weight;
  final Color color;

  @override
  Widget build(BuildContext context) {
    final picture = Symbols.find(name, size, weight);
    if (picture == null) return SizedBox.square(dimension: size);
    return CustomPaint(size: picture.size, painter: _SymbolPainter(picture, color));
  }
}

class _SymbolPainter extends CustomPainter {
  _SymbolPainter(this.picture, this.color);

  final SymbolPicture picture;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) => picture.paint(canvas, size.center(Offset.zero), color);

  @override
  bool shouldRepaint(_SymbolPainter old) => old.picture != picture || old.color != color;
}
