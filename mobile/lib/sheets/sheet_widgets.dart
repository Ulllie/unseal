import 'package:cupertino_ui/cupertino_ui.dart';
import 'package:unseal_native/unseal_native.dart';

import '../theme.dart';
import '../widgets/buttons.dart';

/// Symbols of the sheets.
const sheetSymbols = <SymbolKey>[
  ('plus', 19, SymbolWeight.medium),
  ('chevron.left', 19, SymbolWeight.medium),
  ('chevron.right', 13, SymbolWeight.semibold),
  ('checkmark', 17, SymbolWeight.semibold),
  ('arrow.right.circle', 19, SymbolWeight.regular),
  ('hand.tap', 19, SymbolWeight.regular),
  ('exclamationmark.triangle', 34, SymbolWeight.regular),
  ('exclamationmark.triangle.fill', 13, SymbolWeight.regular),
  ('arrow.triangle.2.circlepath', 13, SymbolWeight.regular),
];

// Dark colours of a sheet, which iOS draws one level above the screen.
const sheetColor = Color(0xFF1C1C1E);
const _cellColor = Color(0xFF2C2C2E);
const _separator = Color.fromRGBO(84, 84, 88, 0.65);

/// [camera]: the sheet shows a native view.
Future<void> showSheet(BuildContext context, ScrollableWidgetBuilder builder, {bool camera = false}) =>
    showCupertinoSheet<void>(context: context, scrollableBuilder: builder, useNestedNavigation: true, hasPlatformViews: camera);

void closeSheet(BuildContext context) => CupertinoSheetRoute.popSheet(context);

/// A page of a sheet: a toolbar, a large title and the content.
class SheetPage extends StatelessWidget {
  const SheetPage({super.key, required this.title, this.leading, this.trailing, required this.child, this.scroll});

  final String title;
  final Widget? leading;
  final Widget? trailing;
  final Widget child;

  /// From the sheet, so that pulling the content down closes it. Without it the content fills the page.
  final ScrollController? scroll;

  @override
  Widget build(BuildContext context) {
    final header = Padding(
      padding: const EdgeInsets.fromLTRB(20, 12, 20, 12),
      child: Semantics(header: true, child: Text(title, style: systemFont(34, weight: FontWeight.w700))),
    );
    return ColoredBox(
      color: sheetColor,
      child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
          child: SizedBox(
            height: 44,
            child: Row(mainAxisAlignment: MainAxisAlignment.spaceBetween, children: [leading ?? const SizedBox(), trailing ?? const SizedBox()]),
          ),
        ),
        Expanded(
          child: scroll != null
              ? ListView(controller: scroll, padding: EdgeInsets.only(bottom: 24 + MediaQuery.paddingOf(context).bottom), children: [header, child])
              : Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [header, Expanded(child: SafeArea(top: false, child: child))]),
        ),
      ]),
    );
  }
}

/// A button of the toolbar: text or a symbol on glass.
class ToolbarButton extends StatelessWidget {
  const ToolbarButton.text(String this.text, {super.key, required this.onPressed, this.prominent = false})
      : symbol = null,
        label = null;
  const ToolbarButton.symbol(String this.symbol, {super.key, required this.onPressed, required String this.label})
      : text = null,
        prominent = false;

  final String? text;
  final String? symbol;
  final String? label;
  final bool prominent;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => Pressable(
        onPressed: onPressed,
        label: label,
        builder: (context, p) => Transform.scale(
          scale: 1 + 0.06 * p,
          child: Container(
            height: 44,
            constraints: const BoxConstraints(minWidth: 44),
            padding: EdgeInsets.symmetric(horizontal: text == null ? 0 : 16),
            decoration: ShapeDecoration(
              color: prominent ? Palette.blue : Palette.white.withValues(alpha: 0.1 + 0.08 * p.clamp(0, 1)),
              shape: StadiumBorder(side: BorderSide(color: Palette.white.withValues(alpha: 0.12), width: 0.5)),
            ),
            child: Center(
              widthFactor: 1,
              child: text != null
                  ? Text(text!, style: systemFont(17, weight: prominent ? FontWeight.w600 : FontWeight.w500))
                  : SystemSymbol(symbol!, size: 19, weight: SymbolWeight.medium, color: Palette.white),
            ),
          ),
        ),
      );
}

/// A group of rows with rounded corners.
class Section extends StatelessWidget {
  const Section({super.key, this.header, this.footer, required this.rows});

  final String? header;
  final String? footer;
  final List<Widget> rows;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 16),
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          if (header != null)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
              child: Text(header!, style: systemFont(17, weight: FontWeight.w600, color: Palette.label2)),
            ),
          ClipRSuperellipse(
            borderRadius: BorderRadius.circular(26),
            child: ColoredBox(
              color: _cellColor,
              child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
                for (final (i, row) in rows.indexed) ...[
                  if (i > 0) const Padding(padding: EdgeInsets.symmetric(horizontal: 16), child: SizedBox(height: 0.5, child: ColoredBox(color: _separator))),
                  row,
                ],
              ]),
            ),
          ),
          if (footer != null)
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 0),
              child: Text(footer!, style: systemFont(13, color: Palette.label2)),
            ),
        ]),
      );
}

class SectionRow extends StatelessWidget {
  const SectionRow({super.key, required this.child, this.onPressed, this.selected});

  final Widget child;
  final VoidCallback? onPressed;

  /// For VoiceOver, in a list of choices.
  final bool? selected;

  @override
  Widget build(BuildContext context) {
    Widget content(double pressed) => ColoredBox(
          color: Palette.white.withValues(alpha: 0.08 * pressed),
          child: ConstrainedBox(
            constraints: const BoxConstraints(minHeight: 52),
            child: Padding(padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 11), child: Align(heightFactor: 1, alignment: Alignment.centerLeft, child: child)),
          ),
        );
    if (onPressed == null) return content(0);
    return Semantics(selected: selected, child: Pressable(onPressed: onPressed, animated: false, builder: (context, p) => content(p)));
  }
}

class ValueRow extends StatelessWidget {
  const ValueRow({super.key, required this.name, required this.value});

  final String name;
  final String value;

  @override
  Widget build(BuildContext context) => SectionRow(
        child: MergeSemantics(
          child: Row(children: [
            Text(name, style: systemFont(17)),
            const SizedBox(width: 12),
            Expanded(child: Text(value, textAlign: TextAlign.end, style: systemFont(17, color: Palette.label2))),
          ]),
        ),
      );
}
