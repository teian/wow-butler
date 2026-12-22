import 'package:intl/date_symbol_data_local.dart';
import 'package:wow_butler/ui/format.dart';

void main() {
  initializeDateFormatting('de');
  for (final n in [999999, 1000000, 1000001, 1100000, 1234567, 1999999, 2000000, 12345678, 123456789, 999999999, 1000000000, 1234567890, 999999999999, 1000000000000]) {
    print('count($n)=${formatCount(n)}');
  }
  final fixed = DateTime.utc(2026, 12, 16, 14, 5, 30).toLocal();
  print('date=${formatDate(fixed)}');
  print('dateTime=${formatDateTime(fixed)}');
  print('dateNull=${formatDate(null)}');
  print('dateTimeNull=${formatDateTime(null)}');
  final now = DateTime.now();
  print('rel_now=${formatRelative(now)}');
  print('rel_30s=${formatRelative(now.subtract(const Duration(seconds: 30)))}');
  print('rel_5min=${formatRelative(now.subtract(const Duration(minutes: 5)))}');
  print('rel_59min=${formatRelative(now.subtract(const Duration(minutes: 59)))}');
  print('rel_1h=${formatRelative(now.subtract(const Duration(hours: 1)))}');
  print('rel_23h=${formatRelative(now.subtract(const Duration(hours: 23)))}');
  print('rel_1d=${formatRelative(now.subtract(const Duration(days: 1)))}');
  print('rel_5d=${formatRelative(now.subtract(const Duration(days: 5)))}');
  print('rel_29d=${formatRelative(now.subtract(const Duration(days: 29)))}');
  print('rel_30d=${formatRelative(now.subtract(const Duration(days: 30)))}');
  print('rel_40d=${formatRelative(now.subtract(const Duration(days: 40)))}');
  print('rel_null=${formatRelative(null)}');
}
