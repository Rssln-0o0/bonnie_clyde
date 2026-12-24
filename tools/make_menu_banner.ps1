# Developer tool. The mod only uploads the baked pixels on first menu open.
param([string]$Preview)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies System.Drawing.Common,System.Drawing.Primitives,System.ComponentModel.Primitives,System.Private.Windows.Core,System.Private.Windows.GdiPlus -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class DuskBanner {
    static readonly Random rng = new Random(79);
    static Color C(string hex) { return ColorTranslator.FromHtml("#"+hex); }
    static SolidBrush B(string hex) { return new SolidBrush(C(hex)); }
    static void Palm(Graphics g, float x, float y, float scale, float tilt) {
        var s = g.Save();
        g.TranslateTransform(x,y); g.ScaleTransform(scale,scale); g.RotateTransform(tilt);
        using(var ink=B("1a1231")) {
            using(var trunk=new GraphicsPath()) {
                trunk.AddBezier(-3,-3,-15,50,-2,149,13,218);
                trunk.AddBezier(13,218,14,228,32,228,35,218);
                trunk.AddBezier(35,218,9,146,-9,55,4,0);
                g.FillPath(ink,trunk);
            }
            for(int side=-1;side<=1;side+=2) {
                for(int k=0;k<6;k++) {
                    var f=g.Save(); g.ScaleTransform(side,1); g.RotateTransform(-68+k*23+rng.Next(-7,7));
                    float len=rng.Next(68,117);
                    using(var pen=new Pen(ink,2.3f)) {
                        float px=0,py=0;
                        for(int j=1;j<=35;j++) {
                            float t=j/35f, xx=len*t, yy=62*t*t-33*t;
                            g.DrawLine(pen,px,py,xx,yy);
                            float a=(float)Math.Sin(t*Math.PI);
                            float h=(float)(10+rng.Next(9))*a;
                            g.FillPolygon(ink,new[]{new PointF(px-2,py+1),new PointF(xx+2,yy-1),new PointF(xx+4+h*.25f,yy+h+2)});
                            if(j%3!=0)g.FillPolygon(ink,new[]{new PointF(px-1,py),new PointF(xx+2,yy+1),new PointF(xx+4,yy-h*.45f)});
                            px=xx;py=yy;
                        }
                    }
                    g.Restore(f);
                }
            }
        }
        g.Restore(s);
    }
    static void Word(Graphics g,string word,float left,float top,float w,float h, bool accent) {
        using(var p=new GraphicsPath())using(var family=new FontFamily(accent?"Arial Black":"Impact")){
            p.AddString(word,family,0,128,new PointF(0,0),StringFormat.GenericTypographic);
            var b=p.GetBounds();
            using(var m=new Matrix(w/b.Width,0,0,h/b.Height,left-b.X*w/b.Width,top-b.Y*h/b.Height))p.Transform(m);
            using(var edge=new Pen(C("190f28"),10))using(var pink=new Pen(C("fb538d"),4)){
                edge.LineJoin=pink.LineJoin=LineJoin.Round;
                var save=g.Save();g.TranslateTransform(1,8);
                g.DrawPath(edge,p);g.DrawPath(pink,p);g.FillPath(B("fb538d"),p);g.Restore(save);
                g.DrawPath(edge,p);
                using(var fill=new LinearGradientBrush(new RectangleF(left,top-1,w,h+2),C(accent?"ffd181":"fffdf2"),C(accent?"ff607f":"ffe3d9"),90))g.FillPath(fill,p);
            }
        }
    }
    public static void Make(string path, string preview) {
        const int W=960,H=216;
        using(var big=new Bitmap(W*2,H*2,PixelFormat.Format32bppPArgb))
        using(var g=Graphics.FromImage(big)) {
            g.ScaleTransform(2,2);g.SmoothingMode=SmoothingMode.AntiAlias;
            using(var sky=new LinearGradientBrush(new Rectangle(0,0,W,H),C("503079"),C("ffbf68"),90)){
                sky.InterpolationColors=new ColorBlend {Positions=new float[]{0,.35f,.67f,1},Colors=new[]{C("503079"),C("cb4e97"),C("ff8069"),C("ffa170")}};
                g.FillRectangle(sky,0,0,W,H);
            }
            for(int j=0;j<76;j++) {
                int y=rng.Next(14,138);
                using(var b=new SolidBrush(Color.FromArgb(rng.Next(10,66),255,185,141)))g.FillEllipse(b,rng.Next(-40,W),y,rng.Next(9,157),rng.Next(1,5));
            }
            for(int j=120;j>63;j-=2)using(var b=new SolidBrush(Color.FromArgb(6,255,183,81)))g.FillEllipse(b,744-j,114-j,2*j,2*j);
            var clip=g.Save();
            using(var circle=new GraphicsPath()){
                circle.AddEllipse(680,50,128,128);g.SetClip(circle);
                using(var sun=new LinearGradientBrush(new Rectangle(680,48,128,132),C("fffbb8"),C("ffac4d"),90)){
                    g.FillRectangle(sun,678,48,134,62);
                    for(int y=112;y<180;y+=10)g.FillRectangle(sun,678,y,134,9-(y-112)/13);
                }
            }
            g.Restore(clip);
            for(int layer=0;layer<2;layer++){
                using(var ink=B(layer==0?"a04876":"492558"))
                for(int x=-10;x<W;){
                    int w=rng.Next(9,28),h=rng.Next(8,39)+(x<665 || x>803 ? rng.Next(8,57):0);
                    if(x>608&&x<643)h+=36;
                    g.FillRectangle(ink,x,177-h,w,h+4);
                    if(h>42){g.FillRectangle(ink,x+3,173-h,w-6,5);g.FillRectangle(ink,x+w/2,161-h,1,14);}
                    for(int y=181-h;y<173;y+=6)for(int i=x+3;i<x+w-1;i+=5)if(rng.Next(5)==0)g.FillRectangle(Brushes.LightSalmon,i,y,2,1);
                    x+=w-1;
                }
            }
            using(var water=new LinearGradientBrush(new Rectangle(0,176,W,40),C("f87588"),C("342153"),90))g.FillRectangle(water,0,176,W,40);
            for(int j=0;j<335;j++){
                int x=rng.Next(W),y=rng.Next(176,H);
                using(var b=B(Math.Abs(x-737)<rng.Next(12,60)?"ffce75":"61295d"))g.FillRectangle(b,x,y,rng.Next(3,38),1);
            }
            using(var shade=new LinearGradientBrush(new Rectangle(0,0,733,H),C("21132f"),Color.Transparent,0f)){
                shade.InterpolationColors=new ColorBlend{Positions=new float[]{0,.55f,1},Colors=new[]{C("221532"),Color.FromArgb(144,45,16,60),Color.FromArgb(0,65,24,77)}};
                g.FillRectangle(shade,0,0,732,H);
            }
            Palm(g,895,43,1.23f,-12);Palm(g,830,113,.65f,-5);Palm(g,27,6,.88f,21);
            using(var pen=new Pen(C("382047"),2)){
                for(int i=0;i<3;i++){int x=612+i*22,y=37-(i%2)*9;
                    g.DrawBezier(pen,x,y,x+6,y,x+8,y+4,x+10,y+5);g.DrawBezier(pen,x+10,y+5,x+11,y+1,x+15,y-2,x+20,y-3);}
            }
            var title=g.Save();
            using(var tx=new Matrix(1,-.035f,-.105f,1,18,12))g.MultiplyTransform(tx);
            Word(g,"BONNIE",37,42,265,102,false);
            Word(g,"&",312,65,78,79,true);
            Word(g,"CLYDE",398,42,224,102,false);
            g.Restore(title);
            using(var letters=new Font("Segoe UI",17,FontStyle.Bold,GraphicsUnit.Pixel)){
                g.DrawString("F R E E   R O A M     /     C O - O P",letters,Brushes.White,43,174);
            }
            using(var small=new Bitmap(W,H,PixelFormat.Format32bppPArgb))
            using(var d=Graphics.FromImage(small)){
                d.InterpolationMode=InterpolationMode.HighQualityBicubic;
                d.PixelOffsetMode=PixelOffsetMode.HighQuality;
                using(var mask=new GraphicsPath()){
                    mask.AddArc(0,0,54,54,180,90);mask.AddArc(W-54,0,54,54,270,90);
                    mask.AddLine(W,27,W,H);mask.AddLine(W,H,0,H);mask.CloseFigure();d.SetClip(mask);
                    d.DrawImage(big,0,0,W,H);
                }
                var data=small.LockBits(new Rectangle(0,0,W,H),ImageLockMode.ReadOnly,PixelFormat.Format32bppPArgb);
                byte[] bytes=new byte[W*H*4];Marshal.Copy(data.Scan0,bytes,0,bytes.Length);
                small.UnlockBits(data);System.IO.File.WriteAllBytes(path,bytes);
                if(!String.IsNullOrEmpty(preview))small.Save(preview,ImageFormat.Png);
            }
        }
    }
}
"@
[DuskBanner]::Make((Join-Path $PSScriptRoot '../mods/bc_coop/assets/dusk.bgra'),$Preview)
