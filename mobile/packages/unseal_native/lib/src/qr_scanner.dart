import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

/// The camera that looks for the QR code of a Mac. The code holds a secret: the native side keeps it and begins the
/// pairing by itself.
class QrScanner extends StatelessWidget {
  const QrScanner({super.key});

  static const _type = 'unseal/qr-scanner';

  @override
  Widget build(BuildContext context) =>
      defaultTargetPlatform == TargetPlatform.android ? const AndroidView(viewType: _type) : const UiKitView(viewType: _type);
}
