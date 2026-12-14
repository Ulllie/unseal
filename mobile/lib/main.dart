import 'package:cupertino_ui/cupertino_ui.dart';
import 'package:unseal_native/unseal_native.dart';

import 'app.dart';
import 'home/home_screen.dart';
import 'sheets/sheet_widgets.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  final client = await UnsealClient.start();
  await Symbols.load(client.ui, homeSymbols(client.snapshot.biometrySymbol));
  runApp(UnsealApp(client: client));
  await Symbols.load(client.ui, sheetSymbols);
}
