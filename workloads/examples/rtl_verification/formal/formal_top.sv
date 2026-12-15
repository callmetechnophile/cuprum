module formal_top (
    input [3:0] a,
    input [3:0] b
);
    wire [4:0] sum;
    simple_adder dut (.a(a), .b(b), .sum(sum));

    always @* begin
        assert (sum == ({1'b0, a} + {1'b0, b}));
    end
endmodule
