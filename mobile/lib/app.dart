import 'package:cupertino_ui/cupertino_ui.dart';
import 'package:unseal_native/unseal_native.dart';

import 'home/home_screen.dart';
import 'strings.dart';
import 'theme.dart';

class UnsealApp extends StatelessWidget {
  const UnsealApp({super.key, required this.client});

  final UnsealClient client;

  @override
  Widget build(BuildContext context) => CupertinoApp(
        title: 'Unseal',
        debugShowCheckedModeBanner: false,
        theme: const CupertinoThemeData(brightness: Brightness.dark, primaryColor: Palette.blue, scaffoldBackgroundColor: Palette.screen),
        home: _Root(client: client),
      );
}

class _Root extends StatefulWidget {
  const _Root({required this.client});

  final UnsealClient client;

  @override
  State<_Root> createState() => _RootState();
}

class _RootState extends State<_Root> {
  bool _alert = false;

  @override
  void initState() {
    super.initState();
    widget.client.addListener(_changed);
  }

  @override
  void dispose() {
    widget.client.removeListener(_changed);
    super.dispose();
  }

  void _changed() {
    setState(() {});
    final banner = widget.client.snapshot.banner;
    if (banner == null || _alert) return;
    _alert = true;
    // After the sheet that caused it has begun to close.
    WidgetsBinding.instance.addPostFrameCallback((_) async {
      if (!mounted) return;
      await showCupertinoDialog<void>(
        context: context,
        builder: (context) => CupertinoAlertDialog(
          title: const Text('Unseal'),
          content: Text(banner),
          actions: [CupertinoDialogAction(isDefaultAction: true, onPressed: () => Navigator.pop(context), child: const Text(Strings.ok))],
        ),
      );
      _alert = false;
      widget.client.dismissBanner();
    });
  }

  @override
  Widget build(BuildContext context) {
    final fatal = widget.client.snapshot.fatal;
    return fatal == null ? HomeScreen(client: widget.client) : _CannotWork(reason: fatal);
  }
}

class _CannotWork extends StatelessWidget {
  const _CannotWork({required this.reason});

  final String reason;

  @override
  Widget build(BuildContext context) => ColoredBox(
        color: CupertinoColors.black,
        child: SafeArea(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Center(
              child: Column(mainAxisSize: MainAxisSize.min, children: [
                const SystemSymbol('lock.slash', size: 34, color: Palette.white),
                const SizedBox(height: 12),
                Text(Strings.cannotWork, textAlign: TextAlign.center, style: systemFont(17, weight: FontWeight.w600)),
                const SizedBox(height: 12),
                Text(reason, textAlign: TextAlign.center, style: systemFont(17, color: Palette.label2)),
              ]),
            ),
          ),
        ),
      );
}
