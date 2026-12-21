import { curves } from '@kit.ArkUI';

@Component
export struct BottomTabItem {
  @Prop active: boolean = false;
  @Prop label: ResourceStr = '';
  icon: Resource = $r('sys.symbol.square_grid_2x2');
  activeIcon: Resource = $r('sys.symbol.square_grid_2x2');
  onSelect: () => void = () => {};

  build() {
    Column({ space: 3 }) {
      SymbolGlyph(this.active ? this.activeIcon : this.icon)
        .fontSize(22)
        .fontColor([this.active
          ? $r('sys.color.ohos_id_color_emphasize')
          : $r('app.color.text_secondary')])
        .renderingStrategy(SymbolRenderingStrategy.MULTIPLE_OPACITY)
        .translate({ y: this.active ? -2 : 0 })
        .animation({ curve: curves.springMotion(0.32, 0.85) })
      Text(this.label)
        .fontSize(10.5)
        .fontWeight(this.active ? FontWeight.Medium : FontWeight.Normal)
        .fontColor(this.active
          ? $r('sys.color.ohos_id_color_emphasize')
          : $r('app.color.text_secondary'))
    }
    .layoutWeight(1)
    .height(60)
    .justifyContent(FlexAlign.Center)
    .alignItems(HorizontalAlign.Center)
    .onClick(() => this.onSelect())
  }
}

@Component
export struct SidebarNavItem {
  @Prop active: boolean = false;
  @Prop label: ResourceStr = '';
  icon: Resource = $r('sys.symbol.square_grid_2x2');
  activeIcon: Resource = $r('sys.symbol.square_grid_2x2');
  onSelect: () => void = () => {};

  build() {
    Row({ space: 12 }) {
      SymbolGlyph(this.active ? this.activeIcon : this.icon)
        .fontSize(20)
        .fontColor([this.active
          ? $r('sys.color.ohos_id_color_emphasize')
          : $r('app.color.text_secondary')])
        .renderingStrategy(SymbolRenderingStrategy.MULTIPLE_OPACITY)
      Text(this.label)
        .fontSize(15)
        .fontWeight(this.active ? FontWeight.Medium : FontWeight.Normal)
        .fontColor(this.active
          ? $r('sys.color.ohos_id_color_emphasize')
          : $r('app.color.text_primary'))
        .layoutWeight(1)
        .maxLines(1)
        .textOverflow({ overflow: TextOverflow.Ellipsis })
    }
    .width('100%')
    .height(44)
    .padding({ left: 14, right: 14 })
    .borderRadius(12)
    .backgroundColor(this.active ? $r('app.color.inset_background') : Color.Transparent)
    .onClick(() => this.onSelect())
  }
}

@Component
export struct SidebarWizardStepItem {
  @Prop stepIndex: number = 0;
  @Prop active: boolean = false;
  @Prop label: ResourceStr = '';
  onSelect: () => void = () => {};

  build() {
    Row({ space: 10 }) {
      Text(`${this.stepIndex + 1}`)
        .fontSize(12)
        .fontWeight(FontWeight.Medium)
        .fontColor(this.active ? Color.White : $r('app.color.text_secondary'))
        .textAlign(TextAlign.Center)
        .width(22)
        .height(22)
        .borderRadius(11)
        .backgroundColor(this.active
          ? $r('sys.color.ohos_id_color_emphasize')
          : $r('app.color.inset_background'))
      Text(this.label)
        .fontSize(14.5)
        .fontWeight(this.active ? FontWeight.Medium : FontWeight.Normal)
        .fontColor(this.active
          ? $r('app.color.text_primary')
          : $r('app.color.text_secondary'))
        .layoutWeight(1)
        .maxLines(1)
        .textOverflow({ overflow: TextOverflow.Ellipsis })
    }
    .width('100%')
    .height(42)
    .padding({ left: 12, right: 12 })
    .borderRadius(12)
    .backgroundColor(this.active ? $r('app.color.inset_background') : Color.Transparent)
    .onClick(() => this.onSelect())
  }
}
